const el = document.elementFromPoint(x, y) || document.body;
const init = {bubbles: true, cancelable: true, composed: true, view: window, clientX: x, clientY: y, button: 2,
  shiftKey: mods.includes('shift'), ctrlKey: mods.includes('ctrl'), altKey: mods.includes('alt'),
  metaKey: mods.includes('cmd')};
const pointer = {pointerId: 1, pointerType: 'mouse', isPrimary: true};
el.dispatchEvent(new PointerEvent('pointerdown', {...init, ...pointer, buttons: 2}));
el.dispatchEvent(new MouseEvent('mousedown', {...init, buttons: 2}));
el.dispatchEvent(new MouseEvent('contextmenu', {...init, buttons: 2}));
el.dispatchEvent(new PointerEvent('pointerup', {...init, ...pointer, buttons: 0}));
el.dispatchEvent(new MouseEvent('mouseup', {...init, buttons: 0}));
return true