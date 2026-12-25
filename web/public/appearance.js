(function () {
  var palettes = ["synapse", "grove", "echo", "tide", "graphite"];
  var palette = "synapse";
  var mode = "system";
  try {
    var p = localStorage.getItem("hippocampus-palette");
    var m = localStorage.getItem("hippocampus-mode");
    if (palettes.indexOf(p) !== -1) palette = p;
    if (m === "light" || m === "dark") mode = m;
  } catch {
    palette = "synapse";
    mode = "system";
  }
  var dark = mode === "dark" || (mode === "system" && !!window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches);
  var root = document.documentElement;
  root.setAttribute("data-palette", palette);
  root.setAttribute("data-scheme", dark ? "dark" : "light");
  var meta = document.querySelector('meta[name="color-scheme"]');
  if (meta) meta.setAttribute("content", mode === "system" ? "light dark" : mode);
})();
