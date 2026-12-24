/** The contrast themes of Windows: the colors on screen are theirs. */
export const contrast = matchMedia("(forced-colors: active)");

/** Is the page of the contrast theme dark? prefers-color-scheme doesn't say it: AudioFocus sets that one itself. */
export function contrastIsDark(): boolean {
  const probe = document.createElement("i");
  probe.style.cssText = "forced-color-adjust: none; color: Canvas";
  document.documentElement.append(probe);
  const [r, g, b] = getComputedStyle(probe).color.match(/[\d.]+/g)!.map(Number);
  probe.remove();
  return 0.299 * r + 0.587 * g + 0.114 * b < 128;
}
