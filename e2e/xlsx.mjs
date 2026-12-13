import { readFile } from "node:fs/promises";
import JSZip from "jszip";

/** Читаем созданную книгу напрямую, включая пути с кириллицей в Windows. */
export async function openWorkbook(path) {
  const zip = await JSZip.loadAsync(await readFile(path), { checkCRC32: true });
  return (name) => {
    const part = zip.file(`xl/${name}.xml`);
    if (!part) throw new Error(`В книге отсутствует xl/${name}.xml`);
    return part.async("string");
  };
}
