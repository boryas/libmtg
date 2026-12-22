// The page names this file with its version, which the engine's files take too.
const v = self.location.search;
const ready = import(`../pkg/libmtg_doomsday.js${v}`).then(async (lib) => { await lib.default(`../pkg/libmtg_doomsday_bg.wasm${v}`); return lib; });

onmessage = async ({ data: { id, fn, ask } }) => {
  try {
    const lib = await ready;
    postMessage({ id, result: JSON.parse(lib[fn](JSON.stringify(ask))) });
  } catch (e) {
    postMessage({ id, result: { error: String(e) } });
  }
};
