// Marks where you are in the contents. The page is complete without it.
const links = new Map(
  [...document.querySelectorAll("nav li a")].map((link) => [link.hash.slice(1), link]),
);
const headings = [...document.querySelectorAll(".chapter h2, .chapter h3")];
let now;
const look = () => {
  const above = headings.filter((heading) => heading.getBoundingClientRect().top < 120);
  const link = links.get(above.at(-1)?.id);
  if (link === now) return;
  now?.removeAttribute("aria-current");
  now = link;
  now?.setAttribute("aria-current", "true");
  now?.scrollIntoView({ block: "nearest" });
};
let waiting = false;
addEventListener(
  "scroll",
  () => {
    if (waiting) return;
    waiting = true;
    requestAnimationFrame(() => {
      waiting = false;
      look();
    });
  },
  { passive: true },
);
look();
