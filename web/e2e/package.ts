import { gzipSync } from "node:zlib";

/** One file of a tar archive: a ustar header, then its bytes padded to 512. */
function tarEntry(name: string, data: Buffer): Buffer {
  const header = Buffer.alloc(512);
  const field = (at: number, length: number, text: string) => header.write(text, at, length, "ascii");
  field(0, 100, name);
  field(100, 8, "0000644\0");
  field(108, 8, "0000000\0");
  field(116, 8, "0000000\0");
  field(124, 12, `${data.length.toString(8).padStart(11, "0")}\0`);
  field(136, 12, `${Math.floor(Date.now() / 1000).toString(8).padStart(11, "0")}\0`);
  field(148, 8, "        ");
  field(156, 1, "0");
  field(257, 8, "ustar\u000000");
  const sum = header.reduce((a, b) => a + b, 0);
  field(148, 8, `${sum.toString(8).padStart(6, "0")}\0 `);

  return Buffer.concat([header, data, Buffer.alloc((512 - (data.length % 512)) % 512)]);
}

/** A `.stithy` package: a gzipped tar of its manifest and its WebAssembly. */
export function pack(manifest: string, wasm: Buffer): Buffer {
  return gzipSync(Buffer.concat([tarEntry("stithy-plugin.toml", Buffer.from(manifest)), tarEntry("plugin.wasm", wasm), Buffer.alloc(1024)]));
}

/** A `.stithy` package of views: its manifest, the files of its `view/` folder and, to answer their calls, WebAssembly. */
export function packViews(manifest: string, files: Record<string, string>, wasm?: Buffer): Buffer {
  return gzipSync(Buffer.concat([tarEntry("stithy-plugin.toml", Buffer.from(manifest)), ...(wasm ? [tarEntry("plugin.wasm", wasm)] : []), ...Object.entries(files).map(([name, text]) => tarEntry(`view/${name}`, Buffer.from(text))), Buffer.alloc(1024)]));
}

/** A `.stithy` package of any files besides its manifest and WebAssembly (`view/…`, `migrations/…`). */
export function packFiles(manifest: string, wasm: Buffer, files: Record<string, string>): Buffer {
  return gzipSync(Buffer.concat([tarEntry("stithy-plugin.toml", Buffer.from(manifest)), tarEntry("plugin.wasm", wasm), ...Object.entries(files).map(([name, text]) => tarEntry(name, Buffer.from(text))), Buffer.alloc(1024)]));
}
