import wasmUrl from './decoder.wasm?url';
import { createDecoder, type WindowRequest } from './window';

const scope = self as unknown as { postMessage(message: unknown, transfer?: Transferable[]): void; onmessage: ((event: MessageEvent<WindowRequest & { id: number }>) => void) | null };
const decoder = fetch(wasmUrl).then(async response => {
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return createDecoder(await WebAssembly.compile(await response.arrayBuffer()));
});
decoder.catch(() => {});
scope.onmessage = ({ data }) => {
  void decoder.then(decode => {
    const bytes = decode(data).buffer;
    scope.postMessage({ id: data.id, bytes }, [bytes]);
  }).catch(error => scope.postMessage({ id: data.id, error: error instanceof Error ? error.message : String(error) }));
};
