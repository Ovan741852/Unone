// The KTX2 Worker and Basis transcoder. An export ships this module, the Worker and vendor/basis/
// only when an asset is a KTX2 texture; otherwise the player installs no KTX2 support.
import {KTX2_TRANSCODER_FORMATS,ktx2Error,ktx2SupportedTargets,ktx2TargetFor,ktx2UploadBytes,loadKtx2Image} from './ktx2-images.mjs';
import {openWorker} from './open-worker.mjs';

// One Worker transcodes every file; it starts with the first KTX2 load and loads the transcoder then.
export function createKtx2Transcoder({ WorkerClass = globalThis.Worker, workerUrl = new URL('./ktx2-worker.js', import.meta.url),
  transcoderUrl = new URL('../vendor/basis/basis_transcoder.js', import.meta.url), wasmUrl = new URL('../vendor/basis/basis_transcoder.wasm', import.meta.url) } = {}) {
  let worker = null, next = 0; const pending = new Map();
  function start() {
    if (worker) return worker;
    if (typeof WorkerClass !== 'function') throw ktx2Error('IMAGE_ASSET_KTX2_TRANSCODER', 'this browser has no Worker');
    worker = openWorker(workerUrl, WorkerClass);
    worker.onmessage = ({ data }) => {
      const job = pending.get(data?.id); if (!job) return; pending.delete(data.id);
      if (data.error) job.reject(ktx2Error(data.code ?? 'IMAGE_ASSET_KTX2_TRANSCODER', data.error)); else job.resolve(data);
    };
    worker.onerror = event => {
      const error = ktx2Error('IMAGE_ASSET_KTX2_TRANSCODER', String(event?.message || 'the transcoder Worker failed to load'));
      for (const job of pending.values()) job.reject(error); pending.clear(); worker?.terminate?.(); worker = null;
    };
    worker.postMessage({ type: 'init', transcoderUrl: String(transcoderUrl), wasmUrl: String(wasmUrl) });
    return worker;
  }
  return Object.freeze({
    transcode(bytes, target, { signal } = {}) {
      return new Promise((resolve, reject) => {
        const id = ++next, buffer = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
        const abort = () => { pending.delete(id); const error = new Error('IMAGE_ASSET_CANCELLED'); error.name = 'AbortError'; reject(error); };
        if (signal?.aborted) { abort(); return; }
        signal?.addEventListener('abort', abort, { once: true });
        pending.set(id, { resolve: value => { signal?.removeEventListener('abort', abort); resolve(value); }, reject: error => { signal?.removeEventListener('abort', abort); reject(error); } });
        try { start().postMessage({ type: 'transcode', id, bytes: buffer, target, format: KTX2_TRANSCODER_FORMATS[target] }, [buffer]); } catch (error) { pending.delete(id); reject(error); }
      });
    },
    dispose() { worker?.terminate?.(); worker = null; for (const job of pending.values()) job.reject(ktx2Error('IMAGE_ASSET_KTX2_TRANSCODER', 'disposed')); pending.clear(); },
  });
}


let sharedTranscoder = null;
/** What the image broker needs (image-broker.js installKtx2Images): loading, and the bytes a size will upload. */
export const KTX2_IMAGE_SUPPORT = Object.freeze({
  load: (url, options) => loadKtx2Image(url, { ...options, transcoder: (sharedTranscoder ??= createKtx2Transcoder()) }),
  uploadBytes: (width, height) => ktx2UploadBytes(width, height, ktx2TargetFor(width, height, ktx2SupportedTargets())),
});
