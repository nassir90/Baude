#!/bin/sh
# Keep the call at the end so a partial pipe cannot start an install.
install_baude() (
    set -eu
    umask 077
    fail() { echo "Baude: $*" >&2; exit 1; }
    case ${HOME-} in /|'') fail "Set HOME to your home directory." ;; /*) ;; *) fail "HOME must be absolute." ;; esac
    case "$(uname -s) $(uname -m)" in
        'Darwin arm64') target=aarch64-apple-darwin ;;
        'Linux x86_64') target=x86_64-unknown-linux-gnu ;;
        *) fail "Requires an Apple silicon Mac or x86_64 Linux." ;;
    esac
    defaults=yes
    case ${1-} in
        --parts)
            defaults=no
            shift
            [ "$#" -gt 0 ] || fail "Give --parts a list of parts."
            parts=$(printf '%s\n' "$@" | tr ',' ' ') ;;
        '') parts='baude record emission multiplex'
            if [ "$target" = x86_64-unknown-linux-gnu ]; then
                parts='baude record multiplex'
                if [ -z "${DISPLAY-}${WAYLAND_DISPLAY-}" ]; then parts=; fi
            elif [ -n "${SSH_CONNECTION-}" ] && [ -z "${DISPLAY-}" ]; then parts=; fi ;;
        *) fail "Usage: sh install.sh [--parts host,baude,record,multiplex]" ;;
    esac
    set -f
    set --
    if [ "$defaults" = yes ]; then set -- host-blood; fi
    for part in $parts; do
        case ${part%-blood} in
            host) set -- "$@" host-blood ;;
            emission)
                [ "$target" = aarch64-apple-darwin ] || fail "Emission needs macOS."
                set -- "$@" emission-blood ;;
            baude|record|multiplex) set -- "$@" "${part%-blood}-blood" ;;
            *) fail "Unknown part $part" ;;
        esac
    done
    [ "$#" -gt 0 ] || fail "Give --parts a list of parts."
    # A missing directory can be created. A failed stat or listing must stop
    # the whole install before even the host or shell profile changes.
    inspect() {
        perl -MErrno=ENOENT -e '
            for my $dir (@ARGV) {
                if (!lstat $dir) {
                    next if $! == ENOENT;
                    die "Cannot inspect $dir: $!\n";
                }
                -d $dir && -x $dir && opendir(my $dh, $dir) or die "Cannot inspect $dir: $!\n";
                $! = 0;
                while (defined(readdir $dh)) {}
                die "Cannot inspect $dir: $!\n" if $!;
                closedir $dh;
            }
        ' "$@"
    }
    data=$HOME/.local/share
    root=$data/baude-blood
    system=/Applications
    if [ "${BAUDE_SUITE_TEST-}" = 1 ]; then system=$HOME/System/Applications; fi
    if [ "$target" = aarch64-apple-darwin ]; then
        inspect "$HOME/Applications" "$system"
    else
        inspect "$data/applications"
    fi
    inspect "$HOME" "$HOME/.local" "$HOME/.local/bin" "$data" "$root"
    for id in host baude record multiplex emission; do
        inspect "$root/$id-blood" "$root/$id-blood/current"
    done
    tmp=$(mktemp -d "${TMPDIR:-/tmp}/baude.XXXXXXXX")
    trap 'rm -rf "$tmp"' 0
    trap 'exit 1' HUP INT TERM
    feed=${BAUDE_SUITE_FEED:-https://raw.githubusercontent.com/nassir90/Baude/blood-feed/apps.json}
    protocols='=https'
    if [ -n "${BAUDE_SUITE_FEED-}" ]; then
        [ -n "${BAUDE_SUITE_KEY-}" ] || fail "A custom feed requires BAUDE_SUITE_KEY."
        case $feed in
            http://127.0.0.1:*|http://localhost:*) protocols='=https,http' ;;
            https://*) ;;
            *) fail "Use HTTPS or a local test server." ;;
        esac
    fi
    get() { curl -q -g --proto "$protocols" -fsSL --retry 2 -o "$2" -- "$1"; }
    get "$feed" "$tmp/feed"
    perl -MJSON::PP -0777 -e '
        my ($host) = grep { $_->{app} eq "host-blood" && $_->{target} eq $ARGV[0] } @{decode_json(<STDIN>)->{apps}};
        die "No host package for $ARGV[0]\n" unless $host && $host->{file} =~ m{^\S+$} &&
            $host->{sha256} =~ /^[a-f0-9]{64}$/ && $host->{size} =~ /^\d+$/;
        print "$host->{file} $host->{size} $host->{sha256}\n";
    ' "$target" < "$tmp/feed" > "$tmp/meta"
    read -r url size hash < "$tmp/meta"
    case $url in
        https://*|http://*) ;;
        /*) fail "Invalid host URL." ;;
        *) url=${feed%/*}/$url ;;
    esac
    get "$url" "$tmp/host"
    [ "$(wc -c < "$tmp/host")" -eq "$size" ] || fail "Incomplete host download."
    if command -v sha256sum >/dev/null; then sum=$(sha256sum < "$tmp/host")
    else sum=$(shasum -a 256 < "$tmp/host"); fi
    [ "${sum%% *}" = "$hash" ] || fail "Host checksum failed."
    tar -xzf "$tmp/host" -C "$tmp" host-blood/bin/baude-daemon host-blood/release.json
    "$tmp/host-blood/bin/baude-daemon" suite install "$@" </dev/null
    SHELL=${SHELL:-/bin/sh}
    case :$PATH: in
        *:"$HOME/.local/bin":*) ;;
        *)
            case ${SHELL##*/} in
                zsh) profile=${ZDOTDIR:-$HOME}/.zshrc ;;
                bash)
                    profile=$HOME/.bashrc
                    if [ "$target" = aarch64-apple-darwin ]; then
                        profile=$HOME/.bash_profile
                        for f in .bash_profile .bash_login .profile; do
                            if [ -f "$HOME/$f" ]; then profile=$HOME/$f; break; fi
                        done
                    fi ;;
                fish) profile=$HOME/.config/fish/conf.d/baude.fish; mkdir -p "${profile%/*}" ;;
                *) profile=$HOME/.profile ;;
            esac
            if [ -e "$profile" ] && [ ! -f "$profile" ]; then fail "Cannot append to $profile."; fi
            if ! grep -Fqx '# Baude commands' "$profile" 2>/dev/null; then
                {
                    printf '\n# Baude commands\n'
                    case ${SHELL##*/} in
                        fish) echo 'fish_add_path "$HOME/.local/bin"' ;;
                        *) echo 'case :$PATH: in *:"$HOME/.local/bin":*) ;; *) export PATH="$HOME/.local/bin:$PATH" ;; esac' ;;
                    esac
                } >> "$profile"
                echo "Added ~/.local/bin to $profile for new shells."
            fi ;;
    esac
    echo "Installed $*. Run ~/.local/bin/baude list to see versions."
)
install_baude "$@"
