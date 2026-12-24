// Runs inside the page. Some sites (e.g. SoundCloud) play audio through
// elements that are never added to the page, so content.js can't find them.
// When such an element starts playing, put it in an invisible container
// so content.js sees it like any other <audio>.
(() => {
  const originalPlay = HTMLMediaElement.prototype.play;
  let holder = null;

  HTMLMediaElement.prototype.play = function (...args) {
    if (!this.isConnected) {
      if (!holder) {
        holder = document.createElement("div");
        holder.hidden = true;
        holder.id = "audiofocus-hidden-media";
        document.documentElement.appendChild(holder);
      }
      holder.appendChild(this);
      // When it finishes, take it out again so finished sounds don't pile up
      this.addEventListener("ended", () => this.remove(), { once: true });
    }
    return originalPlay.apply(this, args);
  };
})();