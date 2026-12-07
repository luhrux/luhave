/** Put text on the clipboard. The older way is the fallback for web views that refuse the newer one. */
export async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    return;
  } catch (e) {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.appendChild(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    if (!ok) throw e;
  }
}

/**
 * Put a picture on the clipboard, so it can be pasted into a chat. Web views only accept PNG there, so
 * other formats (JPEG) are converted first; the file itself is not changed.
 */
export async function copyImage(bytes: Promise<ArrayBuffer>): Promise<void> {
  if (typeof ClipboardItem === "undefined" || !navigator.clipboard?.write) {
    throw new Error("This system does not let Luhave copy pictures.");
  }
  // The clipboard wants the item right away (while the click still counts); the picture follows.
  const png = (async () => {
    const data = new Uint8Array(await bytes);
    const isPng = data.length > 8 && data[0] === 0x89 && data[1] === 0x50 && data[2] === 0x4e && data[3] === 0x47;
    if (isPng) return new Blob([data], { type: "image/png" });
    const bitmap = await createImageBitmap(new Blob([data]));
    const canvas = document.createElement("canvas");
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    canvas.getContext("2d")?.drawImage(bitmap, 0, 0);
    bitmap.close();
    return await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob((b) => (b ? resolve(b) : reject(new Error("The picture could not be converted."))), "image/png"),
    );
  })();
  await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
}
