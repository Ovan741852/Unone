// Transcodes KTX2 files for ktx2-images.mjs with the Basis Universal transcoder vendored from three.js r179.
// Classic Worker: the transcoder is an Emscripten script that defines the global BASIS.
let ready = null;
function init(transcoderUrl, wasmUrl) {
  ready ??= (async () => {
    importScripts(transcoderUrl);
    const response = await fetch(wasmUrl);
    if (!response.ok) throw Error(`the transcoder ${wasmUrl} answered ${response.status}`);
    const module = await self.BASIS({ wasmBinary: await response.arrayBuffer() });
    module.initializeBasis();
    return module;
  })();
  ready.catch(() => {});
}
function flipRows(data, width, height) {
  const row = width * 4, swap = new Uint8Array(row);
  for (let top = 0, bottom = height - 1; top < bottom; top++, bottom--) {
    const a = top * row, b = bottom * row;
    swap.set(data.subarray(a, a + row)); data.copyWithin(a, b, b + row); data.set(swap, b);
  }
}
async function transcode({ id, bytes, target, format }) {
  const module = await ready;
  const file = new module.KTX2File(new Uint8Array(bytes));
  try {
    if (!file.isValid()) throw Object.assign(Error('the file is not a Basis Universal KTX2 texture'), { code: 'IMAGE_ASSET_KTX2_INVALID' });
    const width = file.getWidth(), height = file.getHeight();
    if (!file.startTranscoding()) throw Error('the transcoder could not start');
    const data = new Uint8Array(file.getImageTranscodedSizeInBytes(0, 0, 0, format));
    if (!file.transcodeImage(data, 0, 0, 0, format, 0, -1, -1)) throw Error(`the transcoder could not produce ${target}`);
    // Files store the bottom row first; RGBA goes back to top first so WebGL's flipY applies as for any image.
    if (target === 'rgba') flipRows(data, width, height);
    self.postMessage({ id, width, height, format: target, hasAlpha: file.getHasAlpha(), data: data.buffer }, [data.buffer]);
  } finally {
    file.close();
    file.delete();
  }
}
self.onmessage = ({ data }) => {
  if (data?.type === 'init') init(data.transcoderUrl, data.wasmUrl);
  else if (data?.type === 'transcode') {
    transcode(data).catch(error => self.postMessage({ id: data.id, code: error?.code ?? 'IMAGE_ASSET_KTX2_TRANSCODER', error: String(error?.message ?? error) }));
  }
};
