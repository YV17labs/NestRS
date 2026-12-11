# The AWS default chain signs a store only where the deployment says `chain`

2026-12-10. An `s3://` store signs as `<PREFIX>_STORAGE__CREDENTIALS` says:
`static`, the default, with `ACCESS_KEY` and `SECRET_KEY` (and `SESSION_TOKEN`
for a temporary pair), an unset pair refusing the boot naming `ACCESS_KEY`; or
`chain`, with what the AWS default chain resolves and no static credential
beside it. Decided by the owner on PR #35 (HatemSaadallah's, which signed with
the chain whenever the pair was unset): the chain is never a fallback for
missing keys. `container.md`'s "an address or a credential is never a default"
holds, and the value is security: an opening is an explicit, visible line.
Stated in full on `/storage/#credentials` and in `StorageCredentials`'
rustdoc.

The chain is resolved here, not by object_store: one source, the first the
deployment's variables name in the order of AWS's SDKs (`signing.rs`,
`resolve`), each of its variables read from the process's own environment
(`EnvSource::get_from_deployment`), every one listed in `READ`, and object_store
handed that source's settings and no other. Each address a fetch dials is
fixed by AWS or checked before it is handed on — the instance's is one of
EC2's two, whether `AWS_EC2_METADATA_SERVICE_ENDPOINT` or its `_MODE` picks it,
any other address refused; a plaintext fetch dials its
link-local or loopback address through no proxy and follows no redirect; one
over `https://` is verified against the store's authorities. The opening line
names the source in `signing`, AWS's provider names (`env`, `web_identity`,
`container`, `instance_metadata`, beside the pair's `static`), the instance's
role at `warn`.

**Refused:**

- **The chain as a fallback for an unset pair**, the PR's design. A secret that
  failed to mount — a typo in a Kubernetes manifest, a rotation that left the
  key out — would boot and sign as whatever role the node, the task or the
  instance holds, with nothing in the deployment saying so: a credential
  chosen by default, and on EC2 one every process on the instance shares.
- **object_store's `AmazonS3Builder::from_env`.** It reads every `AWS_*`
  variable: IMDSv1 through `AWS_IMDSV1_FALLBACK`, an arbitrary metadata
  address through `AWS_METADATA_ENDPOINT`, `AWS_ALLOW_INVALID_CERTIFICATES`,
  and the region and endpoint past `<PREFIX>_STORAGE__*`
  (`storage-port-by-url.md`). It also reads them after `#[nest_rs::main]` has
  published `.env` into the process, so a pair committed for a local MinIO
  would outrank the workload's role.
- **A `.env` file as a source of the chain.** AWS's own tools read the chain's
  variables from the process; a committed file is no deployment's statement
  of a role.
- **Completing half a source from the next.** A token file with no role, or a
  full URI with no token file, says the deployment meant that source: it is
  refused naming the variable missing.
- **Retrying STS's `InvalidIdentityToken`.** It refuses the token itself — its
  issuer, audience or signature — which the deployment fixes; retried, it would
  hold the boot for the whole budget on a refusal every attempt meets. It fails
  at once with the other `4xx`, as `/storage/` says.

**Limits.** The chain reads no shared profile, SSO session or
`credential_process`, which the AWS SDK's does; a laptop exports its `AWS_*`
pair under `chain`, or sets the static pair. Its sources are proved against
in-process doubles of STS, the container endpoints and the instance metadata
service, never AWS's own. object_store's gaps behind it — a panic on an address
its request builder refuses, no way to refuse a proxy or a redirect, fetch
errors quoting the endpoint, STS's address built from the bucket's region,
STS's throttling not retried, no IPv6 metadata mode — are in
`.claude/upstream/object_store.md`, each with what we do in its place.
