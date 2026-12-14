const menu = document.querySelector<HTMLButtonElement>(".menu")!;
const nav = document.querySelector("nav")!;

function setMenu(open: boolean) {
  menu.setAttribute("aria-expanded", String(open));
  nav.classList.toggle("open", open);
}

menu.onclick = () => {
  const open = !nav.classList.contains("open");
  setMenu(open);
  if (open) nav.querySelector("a")!.focus();
};
document.addEventListener("click", (event) => {
  if (!menu.contains(event.target as Node)) setMenu(false);
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && nav.classList.contains("open")) {
    setMenu(false);
    menu.focus();
  }
});
document.addEventListener("focusin", (event) => {
  if (event.target !== menu && !nav.contains(event.target as Node)) setMenu(false);
});

const viewer = document.querySelector("dialog")!;
const title = viewer.querySelector("#viewer-title")!;
const video = viewer.querySelector("video")!;
const zoom = viewer.querySelector<HTMLElement>(".zoom")!;
const still = viewer.querySelector("img")!;
const error = viewer.querySelector("p")!;
error.querySelector("a")!.href = video.src;

viewer.querySelector("button")!.onclick = () => viewer.close();
viewer.onclick = (event) => {
  if (event.target === viewer) viewer.close();
};
viewer.onclose = () => {
  video.pause();
  video.currentTime = 0;
};

function showVideoError() {
  error.hidden = false;
  console.error("Optimizer demo playback failed", video.error);
}

video.onerror = showVideoError;
document.querySelectorAll<HTMLButtonElement>("[data-demo]").forEach((button) => {
  button.onclick = () => {
    title.textContent = "Optimizer demo · Recorded with saved scan data";
    zoom.hidden = true;
    video.hidden = false;
    error.hidden = true;
    viewer.showModal();
    video.play().catch((reason) => {
      if (viewer.open && reason.name !== "AbortError" && reason.name !== "NotAllowedError") showVideoError();
    });
  };
});

const features = document.querySelectorAll<HTMLButtonElement>(".feature-list button");
const screens = document.querySelector<HTMLButtonElement>("#screens")!;
const images = screens.querySelectorAll("img");
features.forEach((feature, selected) => {
  feature.onclick = () => {
    features.forEach((item, index) => item.setAttribute("aria-pressed", String(index === selected)));
    images.forEach((image, index) => (image.hidden = index !== selected));
  };
});

screens.onclick = () => {
  const image = screens.querySelector<HTMLImageElement>("img:not([hidden])")!;
  title.textContent = image.alt;
  still.src = image.src;
  still.alt = image.alt;
  zoom.hidden = false;
  video.hidden = true;
  error.hidden = true;
  viewer.showModal();
  zoom.scrollLeft = 0;
};
