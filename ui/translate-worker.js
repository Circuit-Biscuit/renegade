// The on-device translator (docs/specs/translate.md, D177): Bergamot, the translation engine of
// Firefox, as WebAssembly in this worker of the shell. Mozilla's glue (`loadBergamot`, from the
// `translate` pack, MPL-2.0) runs the wasm; this is Renegade's own. The shell sends a batch of
// plain text once its language pair's files are on this computer: { id, glue, wasm, models:
// { 'de-en': { model, lex, vocab } }, pairs, texts }, the files as addresses under
// renegade://shell/translate/. The engine and each model load once. Each answer is { id, texts }
// or { id, error }. Plain text only: Bergamot's HTML mode stays off, the app checks every answer
// and the page gets text.
'use strict';

// Firefox's (translations-engine.worker.js): the alignment each file needs in the wasm heap, and
// the engine's settings for its models.
const ALIGNMENTS = { model: 256, lex: 64, vocab: 64, srcvocab: 64, trgvocab: 64 };
const CONFIG = {
  'beam-size': '1',
  normalize: '1.0',
  'word-penalty': '0',
  'max-length-break': '128',
  'mini-batch-words': '1024',
  workspace: '128',
  'max-length-factor': '2.0',
  'skip-cost': 'true',
  'cpu-threads': '0',
  quiet: 'true',
  'quiet-translation': 'true',
  alignment: 'soft',
};

let bergamot = null;
let service = null;
// The models loaded, by pair ("de-en").
const models = new Map();

const bytes = async (url) => {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url}: ${response.status}`);
  return response.arrayBuffer();
};

function start(glue, wasm) {
  importScripts(glue);
  return bytes(wasm).then((wasmBinary) => new Promise((resolve, reject) => {
    const module = self.loadBergamot({
      INITIAL_MEMORY: 41_943_040,
      print: () => {},
      onAbort: () => reject(new Error('the translation engine did not start')),
      onRuntimeInitialized: async () => {
        await Promise.resolve();
        resolve(module);
      },
      wasmBinary,
    });
  }));
}

// A language pair's model from its files' addresses: { model, lex?, vocab | srcvocab and trgvocab }.
async function model(pair, files) {
  const memory = {};
  for (const [kind, url] of Object.entries(files)) {
    const data = new Uint8Array(await bytes(url));
    const aligned = new bergamot.AlignedMemory(data.byteLength, ALIGNMENTS[kind]);
    aligned.getByteArrayView().set(data);
    memory[kind] = aligned;
  }
  const vocabs = new bergamot.AlignedMemoryList();
  if (memory.vocab) vocabs.push_back(memory.vocab);
  else {
    vocabs.push_back(memory.srcvocab);
    vocabs.push_back(memory.trgvocab);
  }
  const precision = files.model.endsWith('intgemm8.bin') ? 'int8shiftAll' : 'int8shiftAlphaAll';
  const config = Object.entries({ ...CONFIG, 'gemm-precision': precision })
    .map(([key, value]) => `${key}: ${value}`)
    .join('\n');
  const [from, to] = pair.split('-');
  return new bergamot.TranslationModel(from, to, `\n${config}\n`, memory.model, memory.lex ?? null, vocabs, null);
}

function translate(pairs, texts) {
  const messages = new bergamot.VectorString();
  const options = new bergamot.VectorResponseOptions();
  for (const text of texts) {
    messages.push_back(text);
    options.push_back({ qualityScores: false, alignment: false, html: false });
  }
  const chain = pairs.map((p) => models.get(p));
  const responses = chain.length === 1
    ? service.translate(chain[0], messages, options)
    : service.translateViaPivoting(chain[0], chain[1], messages, options);
  const out = [];
  for (let i = 0; i < texts.length; i++) out.push(responses.get(i).getTranslatedText());
  responses.delete();
  messages.delete();
  options.delete();
  return out;
}

// One thing at a time, in order.
let queue = Promise.resolve();
onmessage = ({ data }) => {
  queue = queue.then(async () => {
    try {
      bergamot ??= await start(data.glue, data.wasm);
      service ??= new bergamot.BlockingService({ cacheSize: 0 });
      for (const [pair, files] of Object.entries(data.models)) {
        if (!models.has(pair)) models.set(pair, await model(pair, files));
      }
      postMessage({ id: data.id, texts: translate(data.pairs, data.texts) });
    } catch (error) {
      postMessage({ id: data.id, error: String(error?.message ?? error) });
    }
  });
};
