/** Marks the page while the keyboard is used, until the mouse is pressed. Nothing
 * in styles.css moves then: with keys everything is there at once. */
export function watchKeys(root = document.documentElement): void {
  const mark = (now: boolean) => () => void root.toggleAttribute("data-keys", now);
  // Before whatever the key or the press does.
  document.addEventListener("keydown", mark(true), { capture: true });
  document.addEventListener("pointerdown", mark(false), { capture: true });
}
