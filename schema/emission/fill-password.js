if (window !== window.top || location.origin !== site) return false;
const visible = e => !e.disabled && !e.readOnly && e.getClientRects().length > 0;
const fields = [...document.querySelectorAll('input[type=password]')].filter(visible);
if (fields.length !== 1 || fields[0].autocomplete === 'new-password') return false;
const field = fields[0];
if (field.form && new URL(field.form.action, location.href).origin !== site) return false;
const login = [...(field.form || document).querySelectorAll('input')].find(e =>
    visible(e) && ['email','text','tel'].includes(e.type) && e.autocomplete !== 'one-time-code');
const fill = (e, value) => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, value);
    e.dispatchEvent(new Event('input', {bubbles:true}));
    e.dispatchEvent(new Event('change', {bubbles:true}));
};
if (login && user) fill(login, user);
if (location.origin !== site || !field.isConnected) return false;
fill(field, password);
return true;
