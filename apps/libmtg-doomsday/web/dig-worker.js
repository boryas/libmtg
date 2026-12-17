import init, * as lib from '../pkg/libmtg_doomsday.js?v=20261217-dig4';

const ready = init('../pkg/libmtg_doomsday_bg.wasm?v=20261217-dig4');

onmessage = async ({ data: { id, fn, ask } }) => {
  try {
    await ready;
    postMessage({ id, result: JSON.parse(lib[fn](JSON.stringify(ask))) });
  } catch (e) {
    postMessage({ id, result: { error: String(e) } });
  }
};
