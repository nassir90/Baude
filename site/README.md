# Baude homepage

Open `index.html` or serve this directory as a static site. No build step.

The two chats, browser and terminals are a scripted replay. The browser uses captures of https://blood-lang.org/ at 540 × 900. The terminal text and generated main.blood come from blood new hello, blood test and blood run with Blood 0.0.22. The landing page uses the native app's logo, icon font and JetBrains Mono (license in `assets/OFL.txt`). Keep the layout aligned with `views/frame/parts.blood`, the chat and composer with `views/chat/lay.blood` and `views/composer`, and the browser pointer and glow with `views/browser/draw.blood` and `kit/glow.blood`.

The team screenshots are from the operator test scenes (build 7e968a1, sample data). Git, Inbox and Record come from tools/public/docs/screenshots. All are lossless WebP exports. The sidebar follows the data-bot and data-chat headings in index.html.

The platform captures are from the desktop code_in_a_tab scene, the Android phone-pages-chat emulator test and the web whole_window scene. Each keeps the original app theme.

The Blood droplet and wordmark are the upstream docs/assets/blood.svg from anomalyco/blood. See assets/blood-LICENSE.txt.

The release build stages this site under public/apps/baude/. For a homepage-only deployment, start with a verified copy of the complete current production public/ tree, including downloads, themes and feeds. From site/, run `node --input-type=module -e 'import {stageHomepage} from "./build_shots.ts"; stageHomepage()'` before the Cloudflare build. Never deploy a homepage-only public/ tree.
