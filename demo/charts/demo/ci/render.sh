#!/usr/bin/env bash
# The chart's lint and render cases: what each app's Secret holds, what the chart refuses
# at install because an app would not run on it, and what its notes warn of. Needs helm 4
# and yq 4 (mikefarah's).
set -euo pipefail

chart="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
# A client dry run reads no cluster: no kubeconfig of the caller's is consulted.
export KUBECONFIG=/dev/null
failures=0

printf -- '-----BEGIN PRIVATE KEY-----\nstand-in\n-----END PRIVATE KEY-----\n' > "$work/signing.pem"
printf -- '-----BEGIN PUBLIC KEY-----\nstand-in\n-----END PUBLIC KEY-----\n' > "$work/verifying.pem"
printf '[{"client_id":"web","client_secret":"stand-in","payload":{},"scopes":[],"resources":[]}]' > "$work/clients.json"

hosts=(
  --set apps.auth.host=auth.example.com
  --set apps.api.host=api.example.com
  --set apps.assistant.host=assistant.example.com
  --set apps.live.host=live.example.com
)
# Nothing publishes the image, so every render but the one proving that names one.
named_image=(--set image.repository=registry.example.com/publish)
# The mail server the worker sends through and the address it sends from, with no default.
sender=(--set config.MAIL__URL=smtps://smtp.example.com --set config.MAIL__FROM=no-reply@publish.example)
settings=(
  "${named_image[@]}"
  "${sender[@]}"
  --set image.tag=1.0.0
  --set ingress.enabled=true
  --set ingress.className=nginx
  --set ingress.tls.secretName=publish-tls
  --set apps.migrate.existingSecret=publish-migrate
  --set config.STORAGE__URL=s3://publish
  --set config.STORAGE__ENDPOINT=https://s3.example.com
)
# `@` reads the value from a file, as `--set-file` does.
secret_values=(
  SEAORM__URL=postgres://publish_app:pass@db:5432/publish
  REDIS__URL=rediss://redis:6379
  REDIS__TRANSCODES__URL=rediss://cache:6379
  STORAGE__ACCESS_KEY=stand-in
  STORAGE__SECRET_KEY=stand-in
  ENCRYPTION__KEY=stand-in
  "AUTHN__PRIVATE_KEY=@$work/signing.pem"
  "AUTHN__PUBLIC_KEY=@$work/verifying.pem"
  "OAUTH__SERVER__CLIENTS=@$work/clients.json"
)

# without <keys…>: the install line's secrets but these, as helm arguments, into $secrets.
# A key is left out of the line rather than set to null, which the schema refuses first.
without() {
  secrets=()
  local entry key value
  for entry in "${secret_values[@]}"; do
    key="${entry%%=*}"
    value="${entry#*=}"
    case " $* " in *" $key "*) continue ;; esac
    if [ "${value#@}" != "$value" ]; then
      secrets+=(--set-file "secrets.$key=${value#@}")
    else
      secrets+=(--set "secrets.$key=$value")
    fi
  done
}

without
line_secrets=("${secrets[@]}")
# The line the READMEs print, first without its trusted proxies.
untrusted=("${settings[@]}" "${hosts[@]}" "${line_secrets[@]}")
install=("${untrusted[@]}" --set config.HTTP__TRUSTED_PROXIES=10.42.0.0/16)

fail() {
  echo "FAIL $current: $*"
  failures=$((failures + 1))
}

render() {
  helm template demo "$chart" --kube-version 1.31.0 "$@" > "$work/out.yaml" 2> "$work/err.txt"
}

# renders <case> <helm args…>: the render succeeds; its output is $work/out.yaml.
renders() {
  current="$1"
  shift
  if render "$@"; then
    echo "ok   $current"
  else
    fail "refused: $(cat "$work/err.txt")"
    return 1
  fi
}

# refuses <case> <pattern> <helm args…>: the render fails, saying what the extended
# regular expression matches.
refuses() {
  current="$1"
  local pattern="$2"
  shift 2
  if render "$@"; then
    fail "rendered, expected a refusal saying: $pattern"
  elif grep -qE -- "$pattern" "$work/err.txt"; then
    echo "ok   $current"
  else
    fail "refused without saying: $pattern — $(cat "$work/err.txt")"
  fi
}

# notes <case> <apps> <helm args…>: the notes an install prints, on one line in
# $work/notes.txt, warn of no trusted proxies for exactly these apps, comma-separated.
# `helm template` prints no notes; a client dry run does, reading no cluster.
notes() {
  current="$1"
  local want="$2" got
  shift 2
  if ! helm install demo "$chart" --dry-run=client "$@" > "$work/out.yaml" 2> "$work/err.txt"; then
    fail "refused: $(cat "$work/err.txt")"
    return
  fi
  sed -n '/^NOTES:$/,$p' "$work/out.yaml" | tr -s ' \n' ' ' > "$work/notes.txt"
  got="$(sed -n 's/.*The chart sees no HTTP__TRUSTED_PROXIES for \([^:]*\):.*/\1/p' "$work/notes.txt")"
  if [ ! -s "$work/notes.txt" ]; then
    fail "the install prints no notes"
  elif [ "$got" = "$want" ]; then
    echo "ok   $current"
  else
    fail "the notes warn for [$got], expected [$want]"
  fi
}

# words: stdin's lines, blanks and document separators dropped, sorted onto one line.
words() {
  sed -e '/^$/d' -e '/^---$/d' | sort | tr '\n' ' '
}

# holds <Secret> <keys…>: the last render's Secret holds exactly these keys, unprefixed.
holds() {
  local name="$1"
  shift
  local want got
  want="$(printf '%s\n' "$@" | words)"
  got="$(yq ea "select(.kind == \"Secret\" and .metadata.name == \"$name\") | .stringData | keys | .[]" "$work/out.yaml" \
    | sed 's/^NESTRS_//' | words)"
  [ "$got" = "$want" ] || fail "Secret $name holds [$got], expected [$want]"
}

# secrets_are <names…>: the last render's Secrets are exactly these.
secrets_are() {
  local want got
  want="$(printf '%s\n' "$@" | words)"
  got="$(yq ea 'select(.kind == "Secret") | .metadata.name' "$work/out.yaml" | words)"
  [ "$got" = "$want" ] || fail "Secrets [$got], expected [$want]"
}

# reads <kind>/<name> <Secret|->: the workload's envFrom names the ConfigMap and this Secret alone.
reads() {
  local kind="${1%%/*}" name="${1#*/}" secret="$2" got want
  got="$(yq ea "select(.kind == \"$kind\" and .metadata.name == \"$name\") | .spec.template.spec.containers[0].envFrom[] | (.configMapRef.name // \"\") + (.secretRef.name // \"\")" "$work/out.yaml" | sed -e '/^$/d' -e '/^---$/d' | tr '\n' ' ')"
  if [ "$kind" = Job ]; then want=""; else want="demo-env "; fi
  [ "$secret" = - ] || want="$want$secret "
  [ "$got" = "$want" ] || fail "$kind $name reads [$got], expected [$want]"
}

# annotation <Deployment> <key>: one annotation of the last render's pod template; empty when absent.
annotation() {
  yq ea "select(.kind == \"Deployment\" and .metadata.name == \"$1\") | .spec.template.metadata.annotations[\"$2\"] // \"\"" "$work/out.yaml"
}

# podenv <Deployment> <key>: one env entry of the last render's Deployment, unprefixed; empty when absent.
podenv() {
  yq ea "select(.kind == \"Deployment\" and .metadata.name == \"$1\") | .spec.template.spec.containers[0].env[] | select(.name == \"NESTRS_$2\") | .value" "$work/out.yaml"
}

# configmap <key>: one key of the last render's ConfigMap, unprefixed; empty when absent.
configmap() {
  yq ea "select(.kind == \"ConfigMap\") | .data[\"NESTRS_$1\"] // \"\"" "$work/out.yaml"
}

# ingresses: each Ingress of the last render as host=class/TLS Secret, sorted onto one line.
# `yq` alone, a document at a time: `ea` would cross every host with every class.
ingresses() {
  yq 'select(.kind == "Ingress") | .spec.rules[0].host + "=" + (.spec.ingressClassName // "") + "/" + (.spec.tls[0].secretName // "")' "$work/out.yaml" | words
}

# ingresses_are <host=class/Secret…>: the last render's Ingresses are exactly these.
ingresses_are() {
  local want got
  want="$(printf '%s\n' "$@" | words)"
  got="$(ingresses)"
  [ "$got" = "$want" ] || fail "Ingresses [$got], expected [$want]"
}

# needs <key> <app>: the pattern of the refusal's line naming a setting an app cannot run without.
needs() {
  echo "- $1, which [a-z., ]*apps\\.$2[ ,]"
}

store=(STORAGE__ACCESS_KEY STORAGE__SECRET_KEY)
jobs=(REDIS__URL REDIS__TRANSCODES__URL ENCRYPTION__KEY)

# --- the install line lints, and each app holds only what it reads ------------------
current="helm lint on the install line"
if helm lint "$chart" --strict --kube-version 1.31.0 "${install[@]}" > "$work/lint.txt" 2>&1; then
  echo "ok   $current"
else
  fail "$(cat "$work/lint.txt")"
fi

if renders "the install line renders" "${install[@]}"; then
  secrets_are demo-api demo-assistant demo-auth demo-live demo-worker
  holds demo-api SEAORM__URL "${jobs[@]}" "${store[@]}" AUTHN__PUBLIC_KEY
  holds demo-assistant SEAORM__URL "${jobs[@]}" "${store[@]}" AUTHN__PUBLIC_KEY
  holds demo-auth SEAORM__URL ENCRYPTION__KEY AUTHN__PRIVATE_KEY AUTHN__PUBLIC_KEY OAUTH__SERVER__CLIENTS
  holds demo-live SEAORM__URL AUTHN__PUBLIC_KEY
  holds demo-worker SEAORM__URL "${jobs[@]}" "${store[@]}"
  for app in api assistant auth live worker; do reads "Deployment/demo-$app" "demo-$app"; done
  reads Job/demo-migrate publish-migrate
  [ "$(configmap AUTHN__ISSUER)" = https://auth.example.com ] || fail "the issuer is not auth's origin"
  for app in api auth live; do
    [ "$(podenv "demo-$app" AUTHN__AUDIENCE)" = "https://$app.example.com" ] || fail "demo-$app's audience is not its own origin"
  done
  checksum="$(annotation demo-live checksum/secret)"
  [ -n "$checksum" ] || fail "live's pods carry no checksum/secret"
  for app in api assistant auth worker; do
    [ "$(annotation "demo-$app" checksum/secret)" = "$checksum" ] || fail "demo-$app's checksum/secret is not every pod's one"
  done
  image="$(yq ea 'select(.kind == "Deployment" or .kind == "Job") | .spec.template.spec.containers[0].image' "$work/out.yaml" | words | tr ' ' '\n' | uniq)"
  [ "$image" = registry.example.com/publish:1.0.0 ] || fail "the workloads run [$image], expected the one image named"
  ingresses_are {api,assistant,auth,live}.example.com=nginx/publish-tls
  # Every Deployment reads the ConfigMap (`reads` above), so each app trusts the same proxies.
  [ "$(configmap HTTP__TRUSTED_PROXIES)" = 10.42.0.0/16 ] || fail "no app is handed the trusted proxies"
  [ "$(configmap STORAGE__URL)" = s3://publish ] || fail "the bucket is not the one named"
  [ "$(configmap STORAGE__ENDPOINT)" = https://s3.example.com ] || fail "the store's endpoint is not the one named"
  [ "$(configmap MAIL__URL)" = smtps://smtp.example.com ] || fail "the mail server is not the one named"
  [ "$(configmap MAIL__FROM)" = no-reply@publish.example ] || fail "the mails' sender is not the one named"
fi

# --- the migrations, which run before the release creates anything but its hooks ------
if renders "the migrations with no Secret of their own read the apps' database URL" \
  "${install[@]}" --set apps.migrate.existingSecret=; then
  holds demo-migrate SEAORM__URL
  reads Job/demo-migrate demo-migrate
fi

# migrates_as <account> <serviceAccount values>: the Job names this account, empty for none,
# and mounts no token. A pod naming the account the chart creates would never start.
migrates_as() {
  local got
  renders "the migrations start, given $2" "${install[@]}" --set "$2" || return 0
  got="$(yq 'select(.kind == "Job") | .spec.template.spec | [.serviceAccountName, .automountServiceAccountToken] | join(" ")' "$work/out.yaml" | words)"
  [ "$got" = "$1 false " ] || fail "the Job's account and token are [$got], expected [$1 false ]"
}
migrates_as "" serviceAccount.create=true
migrates_as "" serviceAccount.create=true,serviceAccount.name=own
migrates_as default serviceAccount.create=false
migrates_as own serviceAccount.create=false,serviceAccount.name=own

if renders "an issuer's annotation leaves each app its own TLS Secret" "${install[@]}" --set ingress.tls.secretName= \
  --set 'ingress.annotations.cert-manager\.io/cluster-issuer=letsencrypt'; then
  ingresses_are api.example.com=nginx/demo-api-tls assistant.example.com=nginx/demo-assistant-tls \
    auth.example.com=nginx/demo-auth-tls live.example.com=nginx/demo-live-tls
  [ "$(yq ea 'select(.kind == "Ingress") | .metadata.annotations["cert-manager.io/cluster-issuer"]' "$work/out.yaml" | words)" \
    = "letsencrypt letsencrypt letsencrypt letsencrypt " ] || fail "an Ingress names no issuer"
fi

# A pod's annotations are read where its Secret is not: a hash of live's Secret alone, the
# database URL beside a public key, would test a guess at the database password offline.
if renders "a secret live does not read rolls live too" "${install[@]}" --set secrets.STORAGE__SECRET_KEY=other; then
  [ "$(annotation demo-live checksum/secret)" != "$checksum" ] || fail "live's checksum hashes its own Secret alone"
fi
printf -- '-----BEGIN PRIVATE KEY-----\nanother\n-----END PRIVATE KEY-----\n' > "$work/other.pem"
if renders "the signing key is in every pod's checksum" "${install[@]}" --set-file "secrets.AUTHN__PRIVATE_KEY=$work/other.pem"; then
  for app in api assistant auth live worker; do
    [ "$(annotation "demo-$app" checksum/secret)" != "$checksum" ] || fail "demo-$app's checksum leaves the signing key out"
  done
fi

# --- an image nobody named --------------------------------------------------------
refuses "no image refuses, saying how to build it" \
  'demo: `image\.repository` is empty.*`docker build -f demo/Dockerfile -t registry\.example\.com/publish:1\.0\.0 \.`.*`image\.repository=registry\.example\.com/publish`' \
  "${hosts[@]}" "${line_secrets[@]}"

# --- an Ingress over TLS with no certificate behind it ------------------------------
no_certificate='demo: `ingress\.tls\.enabled` .*`ingress\.tls\.secretName`.*`cert-manager\.io/issuer` or `cert-manager\.io/cluster-issuer`'
refuses "neither a TLS Secret nor an issuer refuses" "$no_certificate" "${install[@]}" --set ingress.tls.secretName=
refuses "an annotation naming no issuer refuses" "$no_certificate" "${install[@]}" --set ingress.tls.secretName= \
  --set-string 'ingress.annotations.nginx\.ingress\.kubernetes\.io/ssl-redirect=true' \
  --set 'ingress.annotations.cert-manager\.io/issuer=' \
  --set-string 'ingress.annotations.kubernetes\.io/tls-acme=false'
renders "a namespaced issuer's annotation stands for the TLS Secret" "${install[@]}" --set ingress.tls.secretName= \
  --set 'ingress.annotations.cert-manager\.io/issuer=letsencrypt' || true
renders "cert-manager's default issuer stands for the TLS Secret" "${install[@]}" --set ingress.tls.secretName= \
  --set-string 'ingress.annotations.kubernetes\.io/tls-acme=true' || true
if renders "an Ingress without TLS needs no certificate" "${install[@]}" --set ingress.tls.secretName= --set ingress.tls.enabled=false; then
  ingresses_are {api,assistant,auth,live}.example.com=nginx/
fi

# --- each key an app requires refuses the install --------------------------------
for entry in \
  "SEAORM__URL:api assistant auth live worker migrate" \
  "REDIS__URL:api assistant worker" \
  "REDIS__TRANSCODES__URL:api assistant worker" \
  "STORAGE__ACCESS_KEY:api assistant worker" \
  "STORAGE__SECRET_KEY:api assistant worker" \
  "ENCRYPTION__KEY:api assistant auth worker" \
  "AUTHN__PRIVATE_KEY:auth" \
  "AUTHN__PUBLIC_KEY:api assistant auth live" \
  "OAUTH__SERVER__CLIENTS:auth"; do
  key="${entry%%:*}"
  for app in ${entry#*:}; do
    without "$key"
    refuses "no $key refuses $app" "$(needs $key $app)" "${named_image[@]}" "${sender[@]}" "${hosts[@]}" "${secrets[@]}"
  done
done

refuses "no hostname refuses auth" "$(needs SIGN_IN__RESOURCES auth)" "${named_image[@]}" "${sender[@]}" "${line_secrets[@]}"
refuses "no hostname refuses the assistant's resource" "$(needs OAUTH__RESOURCE__RESOURCE assistant)" "${named_image[@]}" "${sender[@]}" "${line_secrets[@]}"
refuses "no issuer's hostname refuses the assistant" "$(needs OAUTH__RESOURCE__AUTHORIZATION_SERVERS assistant)" \
  "${install[@]}" --set apps.auth.host=
for app in api auth live; do
  refuses "no issuer's hostname refuses $app" "$(needs AUTHN__ISSUER $app)" "${install[@]}" --set apps.auth.host=
  refuses "no hostname of its own refuses $app's audience" "$(needs AUTHN__AUDIENCE $app)" \
    "${install[@]}" --set "apps.$app.host="
done
renders "an audience pinned on live stands for its hostname" "${install[@]}" --set apps.live.host= \
  --set apps.live.config.AUTHN__AUDIENCE=https://live.example.com || true
renders "pinned settings stand for the hostnames" "${named_image[@]}" "${sender[@]}" "${line_secrets[@]}" \
  --set config.SIGN_IN__RESOURCES=https://api.example.com \
  --set config.OAUTH__RESOURCE__RESOURCE=https://assistant.example.com \
  --set config.OAUTH__RESOURCE__AUTHORIZATION_SERVERS=https://auth.example.com \
  --set config.AUTHN__ISSUER=https://auth.example.com \
  --set apps.api.config.AUTHN__AUDIENCE=https://api.example.com \
  --set apps.auth.config.AUTHN__AUDIENCE=https://auth.example.com \
  --set apps.live.config.AUTHN__AUDIENCE=https://live.example.com || true
refuses "an empty value is no value" "$(needs STORAGE__URL worker)" "${install[@]}" --set config.STORAGE__URL=
refuses "an empty secret is no secret" "$(needs REDIS__URL api)" "${install[@]}" --set secrets.REDIS__URL=
refuses "no mail server refuses the worker" "$(needs MAIL__URL worker)" "${install[@]}" --set config.MAIL__URL=
refuses "no sender refuses the worker" "$(needs MAIL__FROM worker)" "${install[@]}" --set config.MAIL__FROM=
if renders "the mail server's credentials reach the worker alone" "${install[@]}" \
  --set secrets.MAIL__USERNAME=publish --set secrets.MAIL__PASSWORD=stand-in; then
  holds demo-worker SEAORM__URL "${jobs[@]}" "${store[@]}" MAIL__USERNAME MAIL__PASSWORD
  holds demo-api SEAORM__URL "${jobs[@]}" "${store[@]}" AUTHN__PUBLIC_KEY
fi
if renders "the key mails are signed with reaches the worker alone" "${install[@]}" \
  --set config.MAIL__DKIM_SELECTOR=s2026 --set-file secrets.MAIL__DKIM_KEY="$work/signing.pem"; then
  holds demo-worker SEAORM__URL "${jobs[@]}" "${store[@]}" MAIL__DKIM_KEY
  holds demo-api SEAORM__URL "${jobs[@]}" "${store[@]}" AUTHN__PUBLIC_KEY
fi

# --- who a release's mails go to ----------------------------------------------------
redirected='MAIL__REDIRECT_TO, handed to apps\.worker, sends every mail to one address'
to_qa=(--set config.MAIL__REDIRECT_TO=qa@publish.example)
for environment in staging stage; do
  refuses "$environment with no answer to where its mails go refuses the worker" "$(needs MAIL__REDIRECT_TO worker)" \
    "${install[@]}" --set environment=$environment
done
renders "staging sending every mail to one address" "${install[@]}" --set environment=staging "${to_qa[@]}" || true
renders "staging writing to the real recipients" "${install[@]}" --set environment=staging --set config.MAIL__REDIRECT_TO=none || true
renders "staging reading its one address from a file" "${install[@]}" --set environment=staging \
  --set apps.worker.config.MAIL__REDIRECT_TO_FILE=/vault/redirect || true
for environment in production live; do
  refuses "$environment sending every mail to one address refuses" "$redirected" "${install[@]}" --set environment=$environment "${to_qa[@]}"
done
if grep -qF qa@publish.example "$work/err.txt"; then fail "the refusal quotes the address"; fi
refuses "production sending every mail to an address in the worker's extraEnv refuses" "$redirected" "${install[@]}" \
  --set apps.worker.extraEnv[0].name=NESTRS_MAIL__REDIRECT_TO --set apps.worker.extraEnv[0].value=qa@publish.example
renders "production writing to the real recipients" "${install[@]}" --set config.MAIL__REDIRECT_TO=none || true

# --- a value the chart cannot see is no refusal ----------------------------------
without OAUTH__SERVER__CLIENTS
renders "a key handed through extraEnv is seen" "${named_image[@]}" "${sender[@]}" "${hosts[@]}" "${secrets[@]}" \
  --set apps.auth.extraEnv[0].name=NESTRS_OAUTH__SERVER__CLIENTS \
  --set apps.auth.extraEnv[0].valueFrom.secretKeyRef.name=clients \
  --set apps.auth.extraEnv[0].valueFrom.secretKeyRef.key=clients.json || true
without AUTHN__PRIVATE_KEY
renders "a key read from a file is seen" "${named_image[@]}" "${sender[@]}" "${hosts[@]}" "${secrets[@]}" \
  --set apps.auth.config.AUTHN__PRIVATE_KEY_FILE=/vault/secrets/signing.pem || true
if renders "a Secret of your own replaces the chart's for every app" "${named_image[@]}" "${sender[@]}" "${hosts[@]}" --set defaults.existingSecret=mine; then
  secrets_are
  for app in api assistant auth live worker; do
    reads "Deployment/demo-$app" mine
    [ -z "$(annotation "demo-$app" checksum/secret)" ] || fail "demo-$app's pods roll on a Secret the chart does not write"
  done
  reads Job/demo-migrate mine
fi
renders "a blank secrets beside a Secret of your own" "${named_image[@]}" "${sender[@]}" "${hosts[@]}" --set defaults.existingSecret=mine --set secrets=null || true
without AUTHN__PRIVATE_KEY OAUTH__SERVER__CLIENTS
auth_own=("${named_image[@]}" "${sender[@]}" "${hosts[@]}" "${secrets[@]}" --set apps.auth.existingSecret=auth-own)
if renders "one app brings its own Secret" "${auth_own[@]}"; then
  secrets_are demo-api demo-assistant demo-live demo-migrate demo-worker
  reads Deployment/demo-auth auth-own
  holds demo-live SEAORM__URL AUTHN__PUBLIC_KEY
fi

# --- a key no app reads, and the old spelling --------------------------------------
refuses "a secret no app reads refuses" "secrets.SIGN_IN__TYPO reaches no app" "${install[@]}" --set secrets.SIGN_IN__TYPO=x
refuses "a secret only an app with its own Secret reads refuses" "secrets.OAUTH__SERVER__CLIENTS reaches no app" \
  "${install[@]}" --set apps.auth.existingSecret=auth-own
refuses "the chart-wide existingSecret is refused naming its place" "defaults.existingSecret" "${named_image[@]}" "${sender[@]}" "${hosts[@]}" --set existingSecret=mine

# --- a social provider is whole or absent -----------------------------------------
if renders "a provider named whole is on" "${install[@]}" \
  --set secrets.SOCIAL__GITHUB__CLIENT_ID=id --set secrets.SOCIAL__GITHUB__CLIENT_SECRET=stand-in; then
  holds demo-auth SEAORM__URL ENCRYPTION__KEY AUTHN__PRIVATE_KEY AUTHN__PUBLIC_KEY OAUTH__SERVER__CLIENTS \
    SOCIAL__GITHUB__CLIENT_ID SOCIAL__GITHUB__CLIENT_SECRET
  holds demo-api SEAORM__URL "${jobs[@]}" "${store[@]}" AUTHN__PUBLIC_KEY
  [ "$(configmap SOCIAL__GITHUB__REDIRECT_URL)" = https://auth.example.com/social/github/callback ] \
    || fail "no redirect derived for github"
  [ -z "$(configmap SOCIAL__GOOGLE__REDIRECT_URL)" ] || fail "a redirect derived for google, which nobody named"
fi
if renders "a client id in config is read" "${install[@]}" \
  --set config.SOCIAL__GOOGLE__CLIENT_ID=id --set secrets.SOCIAL__GOOGLE__CLIENT_SECRET=stand-in; then
  [ -n "$(configmap SOCIAL__GOOGLE__REDIRECT_URL)" ] || fail "no redirect derived for google"
fi
if renders "a client id handed through extraEnv is read" "${install[@]}" --set secrets.SOCIAL__GITHUB__CLIENT_SECRET=stand-in \
  --set apps.auth.extraEnv[0].name=NESTRS_SOCIAL__GITHUB__CLIENT_ID --set apps.auth.extraEnv[0].value=id; then
  [ -n "$(configmap SOCIAL__GITHUB__REDIRECT_URL)" ] || fail "no redirect derived for github"
fi
refuses "a client id without its secret refuses" "$(needs SOCIAL__GITHUB__CLIENT_SECRET auth)" \
  "${install[@]}" --set secrets.SOCIAL__GITHUB__CLIENT_ID=id
refuses "a client secret without its id refuses" "$(needs SOCIAL__GOOGLE__CLIENT_ID auth)" \
  "${install[@]}" --set secrets.SOCIAL__GOOGLE__CLIENT_SECRET=stand-in
refuses "a provider with no hostname to derive its redirect refuses" "$(needs SOCIAL__GITHUB__REDIRECT_URL auth)" \
  "${install[@]}" --set apps.auth.host= --set config.OAUTH__RESOURCE__AUTHORIZATION_SERVERS=https://auth.example.com \
  --set secrets.SOCIAL__GITHUB__CLIENT_ID=id --set secrets.SOCIAL__GITHUB__CLIENT_SECRET=stand-in
renders "a provider behind a Secret of auth's own is left to it" "${auth_own[@]}" \
  --set config.SOCIAL__GITHUB__REDIRECT_URL=https://auth.example.com/social/github/callback || true

# --- a setting given as `<KEY>_FILE` is that setting --------------------------------
github_redirect=https://auth.example.com/social/github/callback
if renders "a client id read from a file in auth's config derives its redirect" "${install[@]}" \
  --set apps.auth.config.SOCIAL__GITHUB__CLIENT_ID_FILE=/vault/github-id --set secrets.SOCIAL__GITHUB__CLIENT_SECRET=stand-in; then
  [ "$(configmap SOCIAL__GITHUB__REDIRECT_URL)" = "$github_redirect" ] || fail "no redirect derived for github"
fi
if renders "a client id read from a file through extraEnv derives its redirect" "${install[@]}" \
  --set secrets.SOCIAL__GITHUB__CLIENT_SECRET=stand-in \
  --set apps.auth.extraEnv[0].name=NESTRS_SOCIAL__GITHUB__CLIENT_ID_FILE --set apps.auth.extraEnv[0].value=/vault/github-id; then
  [ "$(configmap SOCIAL__GITHUB__REDIRECT_URL)" = "$github_redirect" ] || fail "no redirect derived for github"
fi
if renders "a client id read from a file in config derives its redirect" "${install[@]}" \
  --set config.SOCIAL__GOOGLE__CLIENT_ID_FILE=/vault/google-id --set secrets.SOCIAL__GOOGLE__CLIENT_SECRET=stand-in; then
  [ "$(configmap SOCIAL__GOOGLE__REDIRECT_URL)" = https://auth.example.com/social/google/callback ] \
    || fail "no redirect derived for google"
fi
# An app refuses a setting set both as `<KEY>` and as `<KEY>_FILE`, so a pin as a file
# replaces what the chart derives, as an inline pin does.
if renders "an issuer pinned as a file replaces the derived one" "${install[@]}" --set config.AUTHN__ISSUER_FILE=/vault/issuer; then
  [ -z "$(configmap AUTHN__ISSUER)" ] || fail "the derived issuer stands beside the file pinning it"
fi
if renders "an audience pinned as a file replaces each app's own" "${install[@]}" --set config.AUTHN__AUDIENCE_FILE=/vault/audience; then
  [ -z "$(podenv demo-api AUTHN__AUDIENCE)" ] || fail "api's derived audience stands beside the file pinning it"
fi
refuses "a setting handed under both spellings refuses" "- SEAORM__URL, handed to apps\.api both as" \
  "${install[@]}" --set apps.api.config.SEAORM__URL_FILE=/vault/database-url
refuses "a derived setting handed to one app as a file refuses" "- OAUTH__RESOURCE__RESOURCE, handed to apps\.assistant both as" \
  "${install[@]}" --set apps.assistant.config.OAUTH__RESOURCE__RESOURCE_FILE=/vault/resource

# --- the trusted proxies, which have no default, are in the notes ---------------------
notes "an Ingress with no trusted proxy is noted" "api, assistant, auth, live" "${untrusted[@]}"
grep -qF 'Set `config.HTTP__TRUSTED_PROXIES` to the range the controller'"'"'s pods take, such as 10.42.0.0/16: https://nestrs.dev/http/#trusting-a-proxy' \
  "$work/notes.txt" || fail "the notes name neither the value to set nor its page"
notes "an empty list is noted" "api, assistant, auth, live" "${untrusted[@]}" --set config.HTTP__TRUSTED_PROXIES=
notes "the install line is not noted" "" "${install[@]}"
notes "a list read from a file is not noted" "" "${untrusted[@]}" --set config.HTTP__TRUSTED_PROXIES_FILE=/etc/proxies
notes "no Ingress is not noted" "" "${untrusted[@]}" --set ingress.enabled=false
notes "a list in one app's config or extraEnv is noted for the others" "assistant, live" "${untrusted[@]}" \
  --set apps.api.config.HTTP__TRUSTED_PROXIES=10.42.0.0/16 \
  --set apps.auth.extraEnv[0].name=NESTRS_HTTP__TRUSTED_PROXIES --set apps.auth.extraEnv[0].value=10.42.0.0/16

if [ "$failures" -gt 0 ]; then
  echo "$failures case(s) failed"
  exit 1
fi
echo "every case holds"
