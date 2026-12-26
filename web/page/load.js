// The app's program: fetched packed, and compiled while it's still coming.
const TYPE = { headers: { 'content-type': 'application/wasm' } }

/** `load` is Blood's own fetch of one of the page's files, which throws when there's none. */
export async function program(load) {
  if ('DecompressionStream' in globalThis) try {
    const r = await load('surface.wasm.gz')
    // (a server that says it's packed has had the browser unpack it already)
    const body = r.headers.get('content-encoding') ? r.body : r.body.pipeThrough(new DecompressionStream('gzip'))
    return await WebAssembly.compileStreaming(new Response(body, TYPE))
  } catch (err) { console.warn(`baude: the packed program wouldn't do: ${err.message}`) }
  return WebAssembly.compile(await (await load('surface.wasm')).arrayBuffer())
}
