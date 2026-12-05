// Read the files inside a .zip in the browser. Parts are read with Blob.slice, so a big zip of
// photos is never loaded whole; each photo is then uploaded on its own like a dropped file.

const BAD = "That zip file couldn't be read. Unzip it and drop the folder instead.";
const BIG = "That zip file is too large to read here. Unzip it and drop the folder instead.";

const TYPES: Record<string, string> = { jpg: "image/jpeg", jpeg: "image/jpeg", png: "image/png", webp: "image/webp", heic: "image/heic", heif: "image/heif", csv: "text/csv" };

/** Each file in the zip, with its path inside the zip (folders included). */
export async function unzip(zip: Blob): Promise<{ file: File; path: string }[]> {
  const tailLen = Math.min(zip.size, 22 + 65535);
  const tail = new DataView(await zip.slice(zip.size - tailLen).arrayBuffer());
  let end = -1;
  for (let i = tailLen - 22; i >= 0; i--) {
    if (tail.getUint32(i, true) === 0x06054b50) {
      end = i;
      break;
    }
  }
  if (end < 0) throw new Error(BAD);
  const count = tail.getUint16(end + 10, true);
  const dirSize = tail.getUint32(end + 12, true);
  const dirAt = tail.getUint32(end + 16, true);
  if (count === 0xffff || dirAt === 0xffffffff) throw new Error(BIG);
  const dir = new DataView(await zip.slice(dirAt, dirAt + dirSize).arrayBuffer());
  const utf8 = new TextDecoder();
  const out: { file: File; path: string }[] = [];
  for (let p = 0, n = 0; n < count; n++) {
    if (p + 46 > dir.byteLength || dir.getUint32(p, true) !== 0x02014b50) throw new Error(BAD);
    const flags = dir.getUint16(p + 8, true);
    const method = dir.getUint16(p + 10, true);
    const size = dir.getUint32(p + 20, true);
    const nameLen = dir.getUint16(p + 28, true);
    const skip = nameLen + dir.getUint16(p + 30, true) + dir.getUint16(p + 32, true);
    const at = dir.getUint32(p + 42, true);
    const path = utf8.decode(new Uint8Array(dir.buffer, dir.byteOffset + p + 46, nameLen));
    p += 46 + skip;
    const name = path.split("/").pop() ?? "";
    if (!name || path.startsWith("__MACOSX/") || name.startsWith(".")) continue;
    if (flags & 1) throw new Error("That zip file is password-protected. Unzip it and drop the folder instead.");
    if (size === 0xffffffff || at === 0xffffffff) throw new Error(BIG);
    const local = new DataView(await zip.slice(at, at + 30).arrayBuffer());
    if (local.getUint32(0, true) !== 0x04034b50) throw new Error(BAD);
    const start = at + 30 + local.getUint16(26, true) + local.getUint16(28, true);
    const raw = zip.slice(start, start + size);
    let data: Blob;
    if (method === 0) data = raw;
    else if (method === 8) data = await new Response(raw.stream().pipeThrough(new DecompressionStream("deflate-raw"))).blob();
    else throw new Error(`${name} is packed in a way the app can't read. Unzip it and drop the folder instead.`);
    out.push({ file: new File([data], name, { type: TYPES[name.split(".").pop()!.toLowerCase()] ?? "" }), path });
  }
  return out;
}
