# The framework workspace. `demo/` and `bench/` are separate projects with their
# own Justfiles.

# Warnings fail the each-capability checks in every crate they build. A `cfg` every
# target matches joins `.cargo/config.toml`'s rustflags; `RUSTFLAGS` would replace them.
deny_warnings := "--config=target.'cfg(all())'.rustflags=['-D','warnings']"

_default:
    @just --list

# Format every crate
fmt:
    cargo fmt --all

# Formatting, the workflows' hardening, the names and paths `nestrs lint` holds, read by the CLI of this tree, clippy (nest-rs-resilience's in release too, which compiles what its debug build leaves out), each capability alone, every crate's targets without its default features, the dependency policy, the licence every published crate carries, the line every crate README links nestrs.dev under, and the docs pages and redirect tables the CLI's package holds
lint:
    cargo fmt --all --check
    cargo deny check bans licenses sources
    cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.publish != []) | .manifest_path' | while read -r manifest; do test -f "${manifest%/Cargo.toml}/LICENSE" || { echo "${manifest%/Cargo.toml} carries no LICENSE"; exit 1; }; done
    just _site-links crates/*/README.md
    listed=$(cargo package -p nest-rs-cli --list --allow-dirty); for file in docs/getting-started.mdx docs-redirects/rate-limiting.json; do printf '%s\n' "$listed" | grep -qx "$file" || { echo "nest-rs-cli's package holds no $file: crates/nest-rs-cli/docs links docs/src/content/docs, and docs-redirects links docs/src/redirects"; exit 1; }; done
    actionlint
    zizmor --offline --quiet .github
    cargo run --quiet -p nest-rs-cli -- lint
    cargo clippy --workspace --all-targets --all-features --keep-going -- -D warnings
    cargo clippy -p nest-rs-resilience --release --all-targets --all-features -- -D warnings
    cargo hack check -p nest-rs -p nest-rs-macro-hygiene --each-feature --exclude-all-features --keep-going "{{deny_warnings}}"
    cargo hack check --workspace --no-default-features --all-targets --keep-going "{{deny_warnings}}"
    cargo check -p nest-rs-macro-hygiene --no-default-features --features queue,testing "{{deny_warnings}}"
    cargo check -p nest-rs-macro-hygiene --no-default-features --features authn,testing "{{deny_warnings}}"
    cargo check -p nest-rs-macro-hygiene --no-default-features --features mail,testing "{{deny_warnings}}"

# A link to nestrs.dev is read one way wherever a release ships one as text, a
# crate's README (crates.io) and a rustdoc page (docs.rs), and as the CLI's own
# guards read one (`nest_rs_cli::docs::site_links`). A link is on the line only
# written as a page's route under it (`nest_rs_cli::docs::on_line`): the home,
# with its slash or without, serves whichever major is the latest, and a link
# climbing out of the line with `..` leaves it.
# `src`, rustdoc's source view, is a crate's source as written and is not read.
# A file is read as rendered: each character reference once, as the character
# it is (every numeric one, and each named one the HTML standard gives ASCII
# alone, all a link to the site is written in), and in a README a backslash
# escape as the character it escapes (CommonMark, Backslash escapes).
# Fails on a link to nestrs.dev outside the line Cargo.toml's version belongs to, in the READMEs and rustdoc pages at the given paths
_site-links +paths:
    #!/usr/bin/env bash
    set -euo pipefail
    label='[A-Za-z0-9-]'
    ends='\t\n\x0c\r "<>'
    link='(?<!'"$label"')(?<!'"$label"'\.)((?i:nestrs\.dev))(?!'"$label"'|\.'"$label"')(?=((?:[A-Za-z0-9/._~%#?=&+@:;,-]*[A-Za-z0-9/_~%#=&+@-])?))(?=([^'"$ends"']*))'
    major=$(cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "nest-rs") | .version | split(".")[0]')
    # `on` or `off`, a tab, then `file:line<tab>link` per link, at each host a line writes, a link inside another's included: every line of every *.md and *.html at or under the paths, a symbolic link followed, a `src` folder pruned; `on` only for a page's route under the line, as `nest_rs_cli::docs::on_line` reads one.
    # Under -L a link still typed `l` leads nowhere: it is listed, and perl's `inplace` warning, which a file it cannot open raises, fails the read.
    read_links() {
        find -L "$@" -type d -name src -prune -o \( -type f -o -type l \) \( -name '*.html' -o -name '*.md' \) -print0 | link="$link" ends="$ends" major="$major" xargs -0 -r perl -Mwarnings=FATAL,inplace -ne '
            BEGIN {
                %named = (Tab => "\x09", NewLine => "\x0a", excl => "!", quot => "\x22", QUOT => "\x22", num => "#", dollar => "\x24", percnt => "%", amp => "&", AMP => "&", apos => "\x27", lpar => "(", rpar => ")", ast => "*", midast => "*", plus => "+", comma => ",", period => ".", sol => "/", colon => ":", semi => ";", lt => "<", LT => "<", equals => "=", gt => ">", GT => ">", quest => "?", commat => "\x40", lsqb => "[", lbrack => "[", bsol => "\x5c", rsqb => "]", rbrack => "]", Hat => "^", lowbar => "_", UnderBar => "_", grave => "\x60", DiacriticalGrave => "\x60", lcub => "\x7b", lbrace => "\x7b", verbar => "|", vert => "|", VerticalLine => "|", rcub => "\x7d", rbrace => "\x7d", fjlig => "fj", nbsp => " ");
                $reference = qr/&(?:#(?<decimal>\d+);?|#[xX](?<hex>[0-9A-Fa-f]+);?|(?<name>[A-Za-z][A-Za-z0-9]*);)/;
                $authority = qr{//(?:[^/?#$ENV{ends}]*\@)?\z};
                $goes_on = qr{\A\.?(?::[0-9]*)?(?:/|[?#][A-Za-z0-9])};
                $on_line = qr{\A/\Q$ENV{major}\E\.x/(?:[a-z0-9-]+/)*(?:#[a-z0-9_-]+)?[)\]\x27\x60*]*[.,;:!?]?\z};
                $markdown = qr/\\(?<escaped>[!-\/:-@\[-\x60\x7b-~])|$reference/;
            }
            $read = $ARGV =~ /\.md\z/ ? $markdown : $reference;
            s{$read}{ defined $+{escaped} ? $+{escaped} : defined $+{decimal} ? chr $+{decimal} : defined $+{hex} ? chr hex $+{hex} : $named{ $+{name} } // $& }ge;
            while (/$ENV{link}/g) {
                my ($host, $shown, $written) = ($1, $2, $3);
                next unless $written =~ $goes_on || substr($_, 0, $-[1]) =~ $authority;
                print $written =~ $on_line ? "on" : "off", "\t$ARGV:$.\t\L$host\E$shown\n";
            }
            close ARGV if eof;
        '
    }
    # The control below runs these same two, so an edit to either is checked there.
    off_links() { grep -P '^off\t' | cut -f2- || true; }
    any_on() { grep -qP '^on\t'; }
    # Finding nothing reads exactly like finding nothing wrong.
    control=$(mktemp -d)
    trap 'rm -rf "$control"' EXIT
    mkdir -p "$control/doc/src"
    printf '%s\n' '<a href="https://nestrs&#46;dev/a/">a</a>' 'nestrs.dev&#x2F;b/' 'nestrs.dev/&lt;major&gt;' 'nestrs.dev/x?a=1&amp;amp;b' '<a href="//nestrs.dev">site</a>' '<a href="https://nestrs&period;dev&sol;">site</a>' 'nestrs&#46dev&#x2F;j/ nestrs.dev&num;k nestrs.dev&quest;q' 'nestrs\.dev/l/ nestrs.dev/m/&hellip;' > "$control/doc/page.html"
    printf '%s\n' 'nestrs.dev/c/' > "$control/doc/src/page.html"
    printf '%s\n' 'nestrs.dev/d/' > "$control/doc/page.js"
    printf '%s\n' 'nestrs.dev/g/' > "$control/doc/shared.txt"
    ln -s shared.txt "$control/doc/linked.md"
    printf '%s\n' '[hackathon](https://nestrs.devpost.example/), //nestrs.dev.example/o/, docs.nestrs.dev/o/, notnestrs.dev/o/, my-nestrs.dev/o/ and nestrs.dev-x.example/o/ are other hosts' 'https://nestrs.dev:443/p/ and //user@nestrs.dev/q/ are the site' '[docs](https://u@nestrs.dev:443/) //u@nestrs.dev./r/ //u@nestrs.dev?_x=1 [mail](//u@nestrs.dev) nestrs.dev:443/s/ nestrs.dev./t/ are the site; mail u@nestrs.dev, port nestrs.dev:443, a/b@nestrs.dev:, //x/y@nestrs.dev and // see u@nestrs.dev. are its name' > "$control/doc/host.md"
    printf '%s\n' "[CLI](https://nestrs.dev/${major}.x/cli/). [home](https://NestRS.dev/${major}.x/) //nestrs.dev/${major}.x/cli/diagnostics/#docs, <a href=\"https://nestrs.dev/${major}.x/a-b/#c_d\">" "[up](https://nestrs.dev/${major}.x/../cli/) https://nestrs.dev/${major}.x/%2e%2e/cli/ nestrs.dev/${major}.x/cli nestrs.dev/${major}.x/cli/?q=1 <a href=\"https://nestrs.dev/${major}.x/cli/)/../../../cli/\">" "https://nestrs.dev/${major}.x/&period;&period;/cli/ https://nestrs.dev/${major}.x/.. https://nestrs.dev/${major}.x/CLI/ [y](https://nestrs.dev/?to=https://nestrs.dev/${major}.x/)" > "$control/doc/line.md"
    printf '%s\n' 'https://nestrs.dev/e/.' '[home](https://nestrs.dev) [slash](https://nestrs.dev/)' 'its path on nestrs.dev, not on nestrs.dev. Is it nestrs.dev? No.' 'nestrs.dev#x and nestrs.dev?y' '[NestRS](https://NestRS.dev) and NESTRS.DEV/F/, not on NestRS.dev.' '[x](https://nestrs.dev/a/?to=https://nestrs.dev/b/)' '[NestRS](//nestrs.dev) and //NestRS.dev/n/, the folder sites/nestrs.dev.' '[docs](https://nestrs&#46;dev) and nestrs&period;dev&sol;h&sol;' '[e](https:\/\/nestrs\.dev) and nestrs\&period;dev/i/' > "$control/README.md"
    seen=$(cd "$control" && read_links . | LC_ALL=C sort)
    expected=$(printf '%s\n' $'off\t./README.md:1\tnestrs.dev/e/' $'off\t./README.md:2\tnestrs.dev' $'off\t./README.md:2\tnestrs.dev/' $'off\t./README.md:4\tnestrs.dev#x' $'off\t./README.md:4\tnestrs.dev?y' $'off\t./README.md:5\tnestrs.dev' $'off\t./README.md:5\tnestrs.dev/F/' $'off\t./README.md:6\tnestrs.dev/a/?to=https://nestrs.dev/b/' $'off\t./README.md:6\tnestrs.dev/b/' $'off\t./README.md:7\tnestrs.dev' $'off\t./README.md:7\tnestrs.dev/n/' $'off\t./README.md:8\tnestrs.dev' $'off\t./README.md:8\tnestrs.dev/h/' $'off\t./README.md:9\tnestrs.dev' $'off\t./doc/host.md:2\tnestrs.dev/q/' $'off\t./doc/host.md:2\tnestrs.dev:443/p/' $'off\t./doc/host.md:3\tnestrs.dev' $'off\t./doc/host.md:3\tnestrs.dev./r/' $'off\t./doc/host.md:3\tnestrs.dev./t/' $'off\t./doc/host.md:3\tnestrs.dev:443/' $'off\t./doc/host.md:3\tnestrs.dev:443/s/' $'off\t./doc/host.md:3\tnestrs.dev?_x=1' $'off\t./doc/line.md:2\tnestrs.dev/'"${major}"$'.x/%2e%2e/cli/' $'off\t./doc/line.md:2\tnestrs.dev/'"${major}"$'.x/../cli/' $'off\t./doc/line.md:2\tnestrs.dev/'"${major}"$'.x/cli' $'off\t./doc/line.md:2\tnestrs.dev/'"${major}"$'.x/cli/' $'off\t./doc/line.md:2\tnestrs.dev/'"${major}"$'.x/cli/?q=1' $'off\t./doc/line.md:3\tnestrs.dev/'"${major}"$'.x/' $'off\t./doc/line.md:3\tnestrs.dev/'"${major}"$'.x/../cli/' $'off\t./doc/line.md:3\tnestrs.dev/'"${major}"$'.x/CLI/' $'off\t./doc/line.md:3\tnestrs.dev/?to=https://nestrs.dev/'"${major}"$'.x/' $'off\t./doc/linked.md:1\tnestrs.dev/g/' $'off\t./doc/page.html:1\tnestrs.dev/a/' $'off\t./doc/page.html:2\tnestrs.dev/b/' $'off\t./doc/page.html:3\tnestrs.dev/' $'off\t./doc/page.html:4\tnestrs.dev/x?a=1&amp;b' $'off\t./doc/page.html:5\tnestrs.dev' $'off\t./doc/page.html:6\tnestrs.dev/' $'off\t./doc/page.html:7\tnestrs.dev#k' $'off\t./doc/page.html:7\tnestrs.dev/j/' $'off\t./doc/page.html:7\tnestrs.dev?q' $'off\t./doc/page.html:8\tnestrs.dev/m/&hellip' $'on\t./doc/line.md:1\tnestrs.dev/'"${major}"$'.x/' $'on\t./doc/line.md:1\tnestrs.dev/'"${major}"$'.x/a-b/#c_d' $'on\t./doc/line.md:1\tnestrs.dev/'"${major}"$'.x/cli/' $'on\t./doc/line.md:1\tnestrs.dev/'"${major}"$'.x/cli/diagnostics/#docs' $'on\t./doc/line.md:3\tnestrs.dev/'"${major}"$'.x/')
    [ "$seen" = "$expected" ] || { echo "$seen"; echo "the scan no longer reads its control: every line of an *.md or *.html file outside src, a symbolic link followed, a file's character references and a README's backslash escapes decoded once and before the match, a link read as the host after // and any userinfo, or before a URL's next part past a root's . and a port, the host read whole (a letter, a digit or - beside it, or a . and one, names another host), at each host a link holds, its host in any case and printed in lowercase, each link judged by its own start: on the line only as a page's route under /${major}.x/, its #fragment after it and nothing more up to the space, quote or angle bracket ending it"; exit 1; }
    stray=$(off_links <<< "$seen")
    [ "$stray" = "$(sed -n $'s/^off\t//p' <<< "$expected")" ] || { echo "$stray"; echo "the scan no longer reports its control's off entries, each without its verdict"; exit 1; }
    any_on <<< "$seen" || { echo "the scan no longer finds its control's on entries"; exit 1; }
    if any_on <<< "$(sed -n $'/^off\t/p' <<< "$expected")"; then echo "the scan read off entries alone as holding one on the line"; exit 1; fi
    if read_links "$control/absent" > /dev/null 2>&1; then echo "the scan read a path that does not exist as one holding no link"; exit 1; fi
    ln -s absent "$control/doc/unreadable.md"
    if read_links "$control" > /dev/null 2>&1; then echo "the scan read a file it cannot open as one holding no link"; exit 1; fi
    links=$(read_links {{paths}}) || { echo "the scan could not read every path it was given: a link there was never judged"; exit 1; }
    stray=$(off_links <<< "$links")
    if [ -n "$stray" ]; then
        echo "$stray"
        echo "a link to nestrs.dev outside /${major}.x/, the line Cargo.toml's version belongs to, or not written as a page's route under it (https://nestrs.dev/${major}.x/<page>/, then its #fragment and nothing more): crates.io and docs.rs keep what a release ships (a README writes the segment, a doc comment reads CARGO_PKG_VERSION_MAJOR)"
        exit 1
    fi
    any_on <<< "$links" || { echo "no link to nestrs.dev/${major}.x/ in what was read: the scan stopped matching"; exit 1; }

# Each lockfile is read as committed: one its manifests outgrew fails rather than
# being resolved again. An ignore is judged in the framework's tree, where it is
# decided: a tree that does not reach the crate says nothing about it. Against a
# base, each tree is judged at the base by the base's own deny.toml, and read
# after the change's: an advisory published between the two reads lands at the
# base, never on the change.
# Every Cargo lockfile the repository owns against RustSec; given a base revision, fails only on what the tree adds to it
audit $base="":
    #!/usr/bin/env bash
    set -euo pipefail
    locks=$(git ls-files Cargo.lock '*/Cargo.lock')
    deny() {
        local manifest=$1/${2%Cargo.lock}Cargo.toml allow=
        [ "$2" = Cargo.lock ] || allow=advisory-not-detected
        shift 2
        cargo deny --locked "$@" --manifest-path "$manifest" check advisories ${allow:+--allow "$allow"}
    }
    status=0
    if [ -z "$base" ]; then
        for lock in $locks; do deny . "$lock" || status=1; done
        exit "$status"
    fi
    completed() {
        jq -R -e 'fromjson? | select(.type == "summary")' "$1" > /dev/null
    }
    # One line per error or warning a JSON run printed: its severity, what it
    # names (the advisory and the crate it hits), and its title.
    diagnostics() {
        jq -R -r 'fromjson? | select(.type == "diagnostic") | .fields
            | select(.severity == "error" or .severity == "warning")
            | .graphs[0].Krate as $krate
            | [.severity,
               if .advisory then "\(.advisory.id) (\(.code)) in \($krate.name) \($krate.version)"
               elif $krate then "\(.code) \($krate.name) \($krate.version)"
               else "\(.code) \(.labels[0].span)" end,
               .message]
            | @tsv' "$1"
    }
    report() {
        if [ -n "${GITHUB_ACTIONS:-}" ]; then echo "::$1 file=$2::$3"; else echo "$1: $2: $3"; fi
    }
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    mkdir "$work/base"
    git archive "$base" | tar -x -C "$work/base"
    for lock in $locks; do
        deny . "$lock" --format json 2> "$work/head.json" || true
        if ! completed "$work/head.json"; then
            jq -R -r 'fromjson? | select(.type == "log" and .fields.level == "ERROR") | .fields.message' "$work/head.json"
            report error "$lock" "cargo-deny could not read this tree"
            status=1
            continue
        fi
        : > "$work/known"
        if [ -f "$work/base/$lock" ]; then
            deny "$work/base" "$lock" --format json 2> "$work/base.json" || true
            completed "$work/base.json" || report warning "$lock" "cargo-deny could not read this tree at $base: each advisory counts as the change's"
            diagnostics "$work/base.json" | awk -F '\t' '$1 == "error" { print $2 }' > "$work/known"
        fi
        while IFS=$'\t' read -r severity subject title; do
            if [ "$severity" = warning ]; then
                report warning "$lock" "$subject: $title"
            elif grep -qxF "$subject" "$work/known"; then
                report warning "$lock" "$subject, already at $base: $title"
            else
                report error "$lock" "$subject, absent at $base: $title"
                status=1
            fi
        done < <(diagnostics "$work/head.json")
    done
    if [ "$status" -eq 0 ]; then
        echo "advisories ok: none absent at $base"
    else
        echo "An error above is this change's to settle: an advisory by the crate's bump, or by an ignore in deny.toml with its reason. \`just audit\` shows what pulls a crate in."
    fi
    exit "$status"

# Tests, one recipe per kind; `just test` runs them all
mod test

# rustdoc over the private items, then as docs.rs builds it: each pass refuses
# a broken link the other cannot see. rustdoc renders a link into a hidden
# `__private` module dead and without a warning, as the bare path
# (`href="crate::__private::…"`), and a trait method's `crate::` link the same on
# an implementor in another crate, so the public pass renders alone and no page
# of it may link there. A third party's trait on a blanket impl renders its own
# (tracing's `Span`, itertools', tokio's `io`), which is not ours to write. A page
# prints a seam in a signature with no link, so what `#[expose]` emits on a row is
# held by its bound's name (`src`, the pages of rustdoc's source view, is excluded).
# A page of nestrs.dev a doc comment names, as a link or in its text, is under
# the line the manifest's version belongs to, read off what each pass rendered
# (`_site-links`); the first pass starts from no page, an earlier run's included.
doc:
    rm -rf "${CARGO_TARGET_DIR:-target}/doc"
    RUSTDOCFLAGS='-D warnings' cargo doc --workspace --all-features --no-deps --keep-going --document-private-items
    just _site-links "${CARGO_TARGET_DIR:-target}/doc"
    rm -rf "${CARGO_TARGET_DIR:-target}/doc"
    RUSTDOCFLAGS='-D warnings' cargo doc --workspace --all-features --no-deps --keep-going
    test -f "${CARGO_TARGET_DIR:-target}/doc/nest_rs/index.html"
    ! grep -rhoE 'href="([^"]*__private[^"]*|crate::[^"]*)"' "${CARGO_TARGET_DIR:-target}/doc" --include='*.html' | grep -vE '"crate::(Span|Itertools::[a-z_]+|io::[A-Za-z]+)"'
    ! grep -rl 'AModelCrossesNoWire' "${CARGO_TARGET_DIR:-target}/doc" --include='*.html' --exclude-dir=src
    just _site-links "${CARGO_TARGET_DIR:-target}/doc"

# Every check CI runs: lint, docs and tests
ci: lint doc test::all
