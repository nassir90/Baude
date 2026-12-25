# SCENE_SETUP for scenes.sh: silent pictures, a video, a sound and a PDF in the seeded chat's folder, as the linked
# scenes name them. For dictation kept while they're opened by a click and left with Escape (voice:click-media, #729):
#
#   SHOT=chat SCENE_SETUP=rust/scenes/media.sh SIZE=1250x1900 \
#       EXTRA="--scene linked --scene voice:click-media --scene wait:80000" rust/scenes/scenes.sh OUT
#
# and again with linked-run or sent:PATH in linked's place; each log ends "voice:click-media passed".
# With voice:click-media:frame, the same in a window of its own. voice:attached, by itself (#737):
# dictation with a file attached, sent to the scene's own made-up agent.
# Needs ffmpeg; on Linux also pipewire with its ALSA plugin and wireplumber 0.5 or later, for a sound output of the
# scene's own, heard by no one.
# (scenes.sh's own home, never yours: it writes over what's there)
if [ -z "${sandbox:-}" ] || [ "$HOME" != "$sandbox/home" ]; then
    echo "media.sh is scenes.sh's SCENE_SETUP, not run by itself" >&2
    exit 1
fi
garden=$HOME/projects/sessions-proj
mkdir -p "$garden/photos" "$garden/plans"
still() { ffmpeg -v error -y -f lavfi -i "color=${1}:s=${2}" -frames:v 1 "${3}" </dev/null; }
still 0xd98a5b 640x420 "$garden/photos/dawn.jpg"
still 0x5b8a5b 640x420 "$garden/photos/west-path.jpg"
still 0x5b5b8a 640x420 "$garden/photos/dusk.jpg"
still 0xe8e2d0 800x500 "$garden/plans/bed-plan.png"
ffmpeg -v error -y -f lavfi -i testsrc=s=320x180:r=15 -f lavfi -i anullsrc=r=44100:cl=mono -t 60 \
    -c:v libx264 -pix_fmt yuv420p -c:a aac "$garden/photos/seedlings.mp4" </dev/null
ffmpeg -v error -y -f lavfi -i anullsrc=r=44100:cl=mono -t 60 -c:a aac "$garden/photos/birdsong.m4a" </dev/null
# (one A5 page, a black band across its top; its cross-reference table counted as it's written)
pdf=$garden/plans/planting-guide.pdf
at=()
printf '%%PDF-1.4\n' >"$pdf"
band='0 0 0 rg 0 495 420 100 re f'
for body in '<< /Type /Catalog /Pages 2 0 R >>' '<< /Type /Pages /Kids [3 0 R] /Count 1 >>' \
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 420 595] /Contents 4 0 R >>' \
    "<< /Length ${#band} >>"$'\n'"stream"$'\n'"$band"$'\n'"endstream"; do
    at+=($(wc -c <"$pdf"))
    printf '%d 0 obj\n%s\nendobj\n' "${#at[@]}" "$body" >>"$pdf"
done
xref=$(($(wc -c <"$pdf")))
{
    printf 'xref\n0 5\n0000000000 65535 f \n'
    printf '%010d 00000 n \n' "${at[@]}"
    printf 'trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n' "$xref"
} >>"$pdf"
# (a document with a picture from the web, served from here: voice:web-picture)
export BAUDE_SCENE_WEB=$garden/plans
printf '# Planting notes\n\nSix beds, with the marigolds at the end nearest the path.\n\n![The beds](https://garden.invalid/bed-plan.png)\n\nCarrots get the deeper soil.\n' >"$garden/plans/notes.md"
# (Linux: no sound output in the sandbox, so nothing would play: one there that plays in real time to nowhere. The app's
# sound goes to it or fails, never to this machine's own devices: ALSA's default is it, and wireplumber (0.5 on: an older
# one doesn't read this) leaves the devices alone)
if [ "$(uname)" = Linux ]; then
    wireplumber=$(wireplumber --version 2>/dev/null | sed -n 's/.*libwireplumber \([0-9.]*\).*/\1/p' | head -1)
    if ! command -v pipewire >/dev/null || [ "$(printf '0.5\n%s\n' "$wireplumber" | sort -V | head -1)" != 0.5 ]; then
        echo "media.sh needs pipewire and wireplumber 0.5 or later (here: ${wireplumber:-none})" >&2
        exit 1
    fi
    mkdir -p "$XDG_CONFIG_HOME/pipewire/pipewire.conf.d" "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d"
    printf '%s\n' 'pcm.!default { type pipewire }' 'ctl.!default { type pipewire }' >"$HOME/.asoundrc"
    printf '%s\n' 'context.objects = [ { factory = adapter args = { factory.name = support.null-audio-sink' \
        'node.name = silent media.class = Audio/Sink audio.position = "FL,FR" object.linger = true } } ]' \
        >"$XDG_CONFIG_HOME/pipewire/pipewire.conf.d/silent.conf"
    printf '%s\n' 'wireplumber.profiles = { main = { hardware.audio = disabled, hardware.bluetooth = disabled,' \
        'hardware.video-capture = disabled } }' >"$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/silent.conf"
    for server in pipewire wireplumber; do
        DBUS_SESSION_BUS_ADDRESS=unix:path=$sandbox/no-bus "$server" >"$out/$server.log" 2>&1 </dev/null &
        pids+=($!)
        for _ in $(seq 50); do [ -S "$XDG_RUNTIME_DIR/pipewire-0" ] && break; sleep 0.1; done
        if ! [ -S "$XDG_RUNTIME_DIR/pipewire-0" ] || ! kill -0 "$!" 2>/dev/null; then
            echo "$server didn't start: $out/$server.log" >&2
            exit 1
        fi
    done
fi
# (the linked-run scene reads its pictures by where the app's started)
cd "$garden"
