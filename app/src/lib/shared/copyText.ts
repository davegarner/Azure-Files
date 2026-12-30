/** Put the text of `field` on the clipboard; false when the system refuses. Call from a click. */
export async function copyField(field: HTMLInputElement): Promise<boolean> {
  field.focus();
  field.select();
  try {
    await navigator.clipboard.writeText(field.value);
    return true;
  } catch {
    // Older web views only have this.
    return document.execCommand("copy");
  }
}
