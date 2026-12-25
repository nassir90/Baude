#!/usr/bin/env bash
# Models on two hosts, drawn offscreen by the GPUI desktop: two throwaway daemons linked as a mesh by a stand-in for
# ssh, "Studio" (the app's own) and "Desk", each with a stand-in Ollama (rust/testkit's fake-ollama); Desk's has a model
# Studio's hasn't. Draws OUT/<scene>-<mode>.png, and says what each chat runs on and what Meta's model was asked.
#   picked    a chat on Studio, moved to the model only Desk has
#   named     a chat on a Claude model no host lists
#   settings  Settings, Meta's model one of Desk's
#   meta      Meta on Studio's local model, asked for full-width text
#   meta-desk Meta on Desk's
#   report, check, prune, pruned, copy, copied, server, mlx, undone, both, both-yes   only by name, with a real Ollama (BAUDE_OLLAMA: its command), two throwaway
#             ones of it with a made-up model apiece: Meta (on a stand-in) asked what's here, which don't work, to
#             remove one and to copy Desk's (the question; then answered yes), to add a server of models and an MLX one; undone: Meta's
#             tools run by hand, a server and an MLX model added, undone, one done again, each step's answer in its log;
#             both: two questions at once (the first shown; then each answered yes)
#   meta-apple Meta on Apple's real on-device model, only by name (BAUDE_APPLE_CLAUDE: apple-claude's build)
#
#   rust/scenes/models.sh OUT [SCENE ...]     MODES="light dark"; BAUDE_PI: pi's own (npm's pi-coding-agent)
#
# No ssh, no real model, nothing of yours read; only the processes it starts are stopped. Needs cargo build
# -p baude-daemon -p baude-testkit and -p frontend-gpui --features snapshot (macOS: and runtime-shaders).
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}/debug
app=${BAUDE_GPUI_BIN:-$target/frontend-gpui} daemon=${BAUDE_DAEMON_BIN:-$target/baude-daemon}
pi=${BAUDE_PI:?where pi is: node_modules/.bin/pi of @earendil-works/pi-coding-agent}
mkdir -p "$1"; out=$(cd "$1" && pwd); shift
scenes=("$@"); [ $# = 0 ] && scenes=(picked named settings meta meta-desk)
big=openai/mesh-desk-ollama/big:32b

one() (
    scene=$1 mode=$2 n=$3
    box=$(mktemp -d /tmp/mds.XXXXXX); pids=()
    cleanup() {
        for p in ${pids[@]+"${pids[@]}"}; do kill "$p" 2>/dev/null; done; sleep 0.5
        for p in ${pids[@]+"${pids[@]}"}; do kill -9 "$p" 2>/dev/null; done; wait 2>/dev/null
        rm -rf "$box"
    }
    trap cleanup EXIT
    for h in studio desk; do mkdir -p "$box/$h"/{home,config/baude,data/baude/network,state,cache,claude}; mkdir -m 700 "$box/$h"/{run,xrun}; done
    echo 192.0.2.1 >"$box/network"
    cat >"$box/ssh" <<S
#!/bin/sh
while [ "\$1" != -- ]; do shift; done
[ -S "$box/\$2/run/host.sock" ] || { echo "ssh: connect to host \$2 port 22: Connection refused" >&2; exit 255; }
BAUDE_RUNTIME_DIR="$box/\$2/run" exec "$daemon" connect
S
    chmod 700 "$box/ssh"
    port_studio=$((41000 + n * 2 + RANDOM % 200 * 40)) port_desk=$((port_studio + 1))
    as() {  # HOST NAME=VALUE… COMMAND…
        local h=$box/$1 port=port_$1; shift
        exec env -i PATH="$PATH" HOME="$h/home" XDG_CONFIG_HOME="$h/config" OLLAMA_HOST="127.0.0.1:${!port}" OLLAMA_MODELS="$h/models" \
            XDG_DATA_HOME="$h/data" XDG_STATE_HOME="$h/state" XDG_CACHE_HOME="$h/cache" XDG_RUNTIME_DIR="$h/xrun" \
            BAUDE_RUNTIME_DIR="$h/run" CLAUDE_CONFIG_DIR="$h/claude" BAUDE_LAUNCHERS="$h/apps" BAUDE_BINS="$h/bin" \
            KUBECONFIG="$h/none" DOCKER_HOST="unix://$h/none.sock" BAUDE_CLAUDE="$target/fake-claude" BAUDE_PI="$pi" \
            FAKE_CLAUDE_LOG="$h/fake.log" FAKE_CLAUDE_SESSION_IDS=1 FAKE_CLAUDE_TRANSCRIPTS=1 BAUDE_MENU_BAR=0 \
            BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1 BAUDE_NETWORK_FILE="$box/network" \
            BAUDE_MESH_ADDRESS=off ${BAUDE_APPLE_CLAUDE:+BAUDE_APPLE_CLAUDE="$BAUDE_APPLE_CLAUDE"} "$@"
    }
    call=(--call "Make the text full width" set_setting '{"name": "full_width", "value": "true"}')
    setup=; case $scene in report|check|prune|pruned|copy|copied|server|mlx|undone|both|both-yes) setup=1 ;; esac
    if [ "$setup" ]; then
        port_lab=$((port_studio - 10000))
        made() { python3 - "$box/$1/models" "$2" "$3" "$4" "$5" <<'P'
import hashlib, json, os, sys
folder, name, tag, size, kept = sys.argv[1:]
os.makedirs(folder + "/blobs", exist_ok=True)
def blob(data):
    digest = hashlib.sha256(data).hexdigest()
    open(f"{folder}/blobs/sha256-{digest}", "wb").write(data)
    return {"digest": f"sha256:{digest}", "size": len(data)}
weights = blob(b"GGUF" + os.urandom(int(size)))
config = blob(json.dumps({"model_format": "gguf", "model_family": "llama", "model_families": ["llama"], "model_type": "1B",
    "file_type": "Q4_0", "architecture": "arm64", "os": "linux", "rootfs": {"type": "layers", "diff_ids": [weights["digest"]]}}).encode())
at = f"{folder}/{kept}/library/{name}"
os.makedirs(at)
json.dump({"schemaVersion": 2, "mediaType": "application/vnd.docker.distribution.manifest.v2+json",
    "config": {"mediaType": "application/vnd.docker.container.image.v1+json", **config},
    "layers": [{"mediaType": "application/vnd.ollama.image.model", **weights}]}, open(f"{at}/{tag}", "w"))
P
        }
        made studio broken 2b 3000000 manifests/registry.ollama.ai; made desk tiny 1b 60000000 manifests-v2/ollama.com  # (as Ollama kept them, and does now)
        # (and an MLX one in Studio's Hugging Face cache, a config and weights of nothing)
        hub=$box/studio/cache/huggingface/hub/models--lab--tiny-4bit; mkdir -p "$hub"/{refs,snapshots/aa11}
        printf aa11 >"$hub/refs/main"; echo '{"model_type": "llama"}' >"$hub/snapshots/aa11/config.json"
        echo '{"chat_template": "{{ messages }}"}' >"$hub/snapshots/aa11/tokenizer_config.json"; head -c 2000000 /dev/zero >"$hub/snapshots/aa11/model.safetensors"
        for h in studio desk; do as $h "${BAUDE_OLLAMA:?where Ollama is}" serve >"$box/$h.ollama" 2>&1 & pids+=("$!"); done
        "$target/fake-ollama" "$port_lab" helper --log "$box/studio.asked" --call "What models" local_models '{}' --call "don't work" check_models '{}' \
            --call "Remove" prune_models '{"models": ["broken:2b"]}' --call "Copy" fetch_model '{"model": "tiny:1b", "host": "Desk"}' \
            --call "bench" add_endpoint "{\"name\": \"Bench\", \"url\": \"http://127.0.0.1:$((port_lab + 1))/v1\"}" --call "MLX" add_mlx_model '{"repo": "lab/tiny-4bit"}' & pids+=("$!")
        "$target/fake-ollama" "$((port_lab + 1))" sketch notes --log "$box/bench.asked" & pids+=("$!")
    else
        "$target/fake-ollama" "$port_studio" small:4b=aaaa1111 "${call[@]}" --log "$box/studio.asked" & pids+=("$!")
        "$target/fake-ollama" "$port_desk" small:4b=aaaa1111 big:32b=bbbb2222 "${call[@]}" --log "$box/desk.asked" & pids+=("$!")
    fi
    mkdir -m 700 "$box/studio/server" "$box/desk/server"
    echo '{"links":[{"where":{"via":"ssh","dest":"desk"}}]}' >"$box/studio/server/links.json"
    echo '{"id": "desk", "name": "Desk"}' >"$box/desk/server/server.json"
    serve() { as "$1" BAUDE_SSH="$3" "$daemon" serve --mesh --no-menu-bar --name "$2" --group scenes --state "$box/$1/server" \
        --socket "$box/$1/run/host.sock" --exit-after-hours 0; }
    serve desk Desk false >"$box/desk.log" 2>&1 </dev/null & pids+=("$!")
    for _ in $(seq 100); do [ -S "$box/desk/run/host.sock" ] && break; sleep 0.1; done
    serve studio Studio "$box/ssh" >"$box/studio.log" 2>&1 </dev/null & pids+=("$!")
    for _ in $(seq 100); do [ -S "$box/studio/run/host.sock" ] && break; sleep 0.1; done
    printf '{"servers": {"desk": {"where": {"via": "unix", "path": "%s"}, "by_hand": true}}}' "$box/desk/run/host.sock" \
        >"$box/studio/data/baude/network/servers.json"
    model=ollama/small:4b allow=false; [ "$scene" = named -o "$setup" ] && model=claude-opus-4-7 allow=true
    printf '{"folders": {"home": ""}, "chats": [{"key": "tea", "folder": "home", "title": "Tea history", "model": "%s", "allow": %s, "prompts": ["Where does tea come from?"]}], "answers": {}}' "$model" "$allow" >"$box/chats.json"
    tea=$( (as studio "$target/seed-scenes" "$box/studio/run/host.sock" "$box/chats.json") 2>"$box/seed.log" | sed -E 's/.*"tea":"([^"]+)".*/\1/')
    [ -n "$tea" ] || cat "$box/seed.log"
    # (Desk's models reached through the mesh first)
    [ "$setup" ] && for _ in $(seq 150); do grep -qs Desk "$box/studio/run/mesh-endpoints.json" && break; sleep 0.1; done
    meta() { echo "{\"meta_model\": \"$1\"}" >"$box/studio/config/baude/settings.json"; }
    args=(--size "${SIZE:-1100x640}" --snapshot "$out/$scene-$mode.png" "--$mode" --cwd "$box/studio/home")
    case $scene in
        picked) args+=(--session "$tea" --scene pick-model:ollama/big:32b --scene "wait:${WAIT:-9000}") ;;
        named) args+=(--session "$tea") ;;
        settings) meta "$big"; args+=(--open settings:meta) ;;
        meta) meta ollama/small:4b; args+=(--scene "meta:Make the text full width" --scene "wait:${WAIT:-15000}") ;;
        meta-desk) meta "$big"; args+=(--scene "meta:Make the text full width" --scene "wait:${WAIT:-15000}") ;;
        report|check|prune|pruned|copy|copied|server|mlx|undone|both|both-yes)
            printf '{"meta_model": "openai/lab/helper", "endpoints": [{"id": "lab", "name": "Lab", "url": "http://127.0.0.1:%s/v1"}]}' \
                "$port_lab" >"$box/studio/config/baude/settings.json"
            case $scene in
                report) say="What models are here?" ;; check) say="Which of Ollama's models don't work?" ;;
                prune|pruned) say="Remove the broken one" ;; both*) say="Remove the broken one and Copy tiny:1b from Desk" ;; server) say="Add my bench server" ;; mlx) say="Add the MLX model here" ;;
                *) say="Copy tiny:1b from Desk" ;;
            esac
            bench="{\"name\": \"Bench\", \"url\": \"http://127.0.0.1:$((port_lab + 1))/v1\"}"
            [ "$scene" = undone ] && { args+=(--scene "meta-tool:add_endpoint:$bench" --scene 'meta-tool:add_mlx_model:{"repo": "lab/tiny-4bit", "name": "Tiny"}' \
                --scene 'meta-tool:model_files:{"model": "tiny:1b", "host": "Desk"}' --scene 'meta-tool:undo:{"action": "a2"}' --scene 'meta-tool:undo:{"action": "a1"}' \
                --scene 'meta-tool:redo:{"action": "a2"}' --scene 'meta-tool:local_models:{}' --scene "wait:${WAIT:-20000}"); }
            [[ $scene = copied || $scene = pruned || $scene = both-yes ]] && args+=(--scene meta-yes)
            [ "$scene" = undone ] || args+=(--scene "meta:$say" --scene "wait:${WAIT:-20000}") ;;
        meta-apple) meta apple; args+=(--scene "meta:${SAY:-Make the text full width}" --scene "wait:${WAIT:-30000}") ;;
    esac
    (cd "$box" && as studio BAUDE_SSH=false "$app" "${args[@]}" ${EXTRA:-}) >"$out/$scene-$mode.log" 2>&1 </dev/null & ui=$!; pids+=("$ui")
    for _ in $(seq 240); do kill -0 "$ui" 2>/dev/null || break; sleep 0.25; done
    echo "$scene $mode: drew $(ls "$out/$scene-$mode.png" 2>&1)"
    grep -hoE '"model": ?"[^"]+"' "$box"/studio/server/sessions/*.json "$box"/studio/server/*/*.json 2>/dev/null | sort | uniq -c
    [ "$setup" ] && for h in studio desk; do find "$box/$h/models" -path "*manifests*" ! -type d | sed "s|.*/models/|  $h has |"; done
    grep -E "panicked" "$out/$scene-$mode.log"
    for h in studio desk; do [ -f "$box/$h.asked" ] && cp "$box/$h.asked" "$out/$scene-$mode.$h.asked"; cp "$box/studio/config/baude/settings.json" "$out/$scene-$mode.settings"; cp "$box/$h.log" "$out/$scene-$mode.$h.log"; [ "$setup" ] && cp "$box/$h.ollama" "$out/$scene-$mode.$h.ollama"; done
    [ -n "${KEEP:-}" ] && cp -R "$box/studio/server" "$out/$scene-$mode.server"
    true
)

n=0
for mode in ${MODES:-light dark}; do
    for scene in "${scenes[@]}"; do one "$scene" "$mode" "$n" & n=$((n + 1)); done
    wait
done
