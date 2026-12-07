let __v;
try { __v = await (async () => {
BODY
})(); } catch (e) { return {"\u2063threw": String(e) + (e && e.stack ? '\n' + e.stack : '')}; }
try { JSON.stringify(__v); return __v === undefined ? null : __v; } catch (e) { return String(__v); }