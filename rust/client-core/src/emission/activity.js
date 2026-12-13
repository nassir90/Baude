// WebKit can recreate the control world between calls. Keep one overlay in
// the document and let the browser own its animation across those calls.
const {stops, fadeIn, hold, fadeOut} = __VIGNETTE__;
const root = document.documentElement;
if (!root) return;
let edge = root.querySelector(':scope > div[data-baude-vignette]');
if (!edge) {
    edge = document.createElement('div');
    edge.setAttribute('data-baude-vignette', '');
    edge.setAttribute('aria-hidden', 'true');
    edge.inert = true;
    const layers = ['bottom', 'top', 'left', 'right']
        .map(direction => `linear-gradient(to ${direction},${stops})`).join(',');
    edge.style.cssText = `all:initial;position:fixed!important;inset:0!important;pointer-events:none!important;z-index:2147483647!important;background:${layers}!important;opacity:0`;
    root.appendChild(edge);
}
const current = edge.getAnimations()[0];
if (current && current.playState === 'running' && current.currentTime <= hold) {
    // Let the first fade-in complete even if tools are firing every frame.
    if (current.currentTime > fadeIn) current.currentTime = fadeIn;
    return;
}
const from = Number(getComputedStyle(edge).opacity);
if (current) current.cancel();
const duration = hold + fadeOut;
const pulse = edge.animate([
    {opacity: from},
    {opacity: 1, offset: Math.min(fadeIn * (1 - from), hold) / duration},
    {opacity: 1, offset: hold / duration},
    {opacity: 0},
], duration);
pulse.onfinish = () => {
    if (!edge.getAnimations().length) edge.remove();
};
