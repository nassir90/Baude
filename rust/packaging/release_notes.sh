#!/usr/bin/env bash
# The notes of a rust-next pre-release: the PRs merged since the previous one and what built. Prints the notes;
# writes the release title to --title-file.
#   release_notes.sh --version V --previous TAG --status DIR --repo OWNER/NAME --title-file FILE
set -euo pipefail
while [ $# -gt 0 ]; do
  case $1 in
    --version) version=$2 ;; --previous) previous=$2 ;; --status) status=$2 ;;
    --repo) repo=$2 ;; --title-file) title_file=$2 ;; *) echo "unknown option $1" >&2; exit 2 ;;
  esac
  shift 2
done
: "${version:?--version}" "${status:?--status}" "${repo:?--repo}" "${title_file:?--title-file}"
previous=${previous:-}

app_name() { case $1 in daemon) echo Daemon ;; gtk) echo "Baude (gtk-rs)" ;; gpui) echo "Baude (GPUI)" ;; *) echo "$1" ;; esac; }
target_name() {
  case $1 in
    aarch64-apple-darwin) echo "macOS arm64" ;; x86_64-apple-darwin) echo "macOS x86_64" ;;
    x86_64-unknown-linux-gnu) echo "Linux x86_64" ;; aarch64-unknown-linux-gnu) echo "Linux arm64" ;;
    x86_64-pc-windows-msvc) echo "Windows x86_64" ;; *) echo "$1" ;;
  esac
}

# (the PRs merged since the previous release: "Merge pull request #N", "... (#N)", or a branch merged by hand,
# looked up by its head)
numbers=()
if [ -n "$previous" ]; then
  while IFS= read -r line; do
    if [[ $line =~ Merge\ pull\ request\ \#([0-9]+) ]] || [[ $line =~ \(\#([0-9]+)\)[[:space:]]*$ ]] || [[ $line =~ ^Merge\ \#([0-9]+) ]]; then
      numbers+=("${BASH_REMATCH[1]}")
    elif [[ $line =~ ^Merge\ (remote-tracking\ )?(branch\ )?\'?(origin/)?([A-Za-z0-9._/-]+) ]]; then
      n=$(gh pr list --repo "$repo" --head "${BASH_REMATCH[4]}" --state all --json number --limit 1 -q '.[0].number' 2>/dev/null || true)
      [ -n "$n" ] && numbers+=("$n")
    fi
  done < <(git log --merges --first-parent --reverse --format=%s "$previous..HEAD")
fi

{
  if [ -n "$previous" ]; then echo "## Merged since $previous"; else echo "## In this release"; fi
  seen=" "
  for n in ${numbers[@]+"${numbers[@]}"}; do
    case $seen in *" $n "*) continue ;; esac
    seen="$seen$n "
    echo "- #$n $(gh pr view "$n" --repo "$repo" --json title -q .title 2>/dev/null || true)"
  done
  [ "$seen" = " " ] && echo "- No PRs merged"
  echo
  echo "## Builds"
  echo
  echo "| App | Target | |"
  echo "|---|---|---|"
  cat "$status"/*.tsv 2>/dev/null | while IFS=$'\t' read -r app target result; do
    [ -n "$app" ] && echo "| $(app_name "$app") | $(target_name "$target") | $result |"
  done
  echo
  echo "No package is signed or notarised: on macOS, right-click → Open the first time."
}
printf 'Baude Rust %s' "$version" > "$title_file"
