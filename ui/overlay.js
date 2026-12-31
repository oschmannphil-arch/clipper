const box = document.getElementById("message");
window.__TAURI__.event.listen("message", ({ payload }) => {
  box.textContent = payload;
  box.classList.remove("play");
  void box.offsetWidth; // Animation neu starten
  box.classList.add("play");
});
