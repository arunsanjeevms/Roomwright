import { useEffect } from "react";

/** How many things come in one after the other before the rest comes at once. */
const IN_TURN = 11;

/**
 * Lets everything marked with `data-rise` come in when it is first seen.
 *
 * The published page is complete before any script runs. So only what is still below
 * the window is hidden here, and what somebody already sees stays as it is.
 */
export function useRising() {
  useEffect(() => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const watcher = new IntersectionObserver(
      (entries) => {
        let turn = 0;
        for (const { isIntersecting, target } of entries) {
          const element = target as HTMLElement;
          const isWaiting = element.dataset.wait !== undefined;
          if (isIntersecting) {
            watcher.unobserve(element);
            if (!isWaiting) continue;
            element.style.setProperty("--turn", String(Math.min(turn++, IN_TURN)));
            delete element.dataset.wait;
            element.dataset.came = "";
          } else if (!isWaiting && element.getBoundingClientRect().top > window.innerHeight * 0.9) {
            element.dataset.wait = "";
          }
        }
      },
      { rootMargin: "0px 0px -9% 0px" },
    );
    const look = (root: ParentNode) =>
      root.querySelectorAll<HTMLElement>("[data-rise]").forEach((one) => watcher.observe(one));
    look(document);
    // The list of features changes when somebody filters it.
    const news = new MutationObserver((changes) => {
      for (const { addedNodes } of changes) {
        for (const node of addedNodes) {
          if (!(node instanceof HTMLElement)) continue;
          if (node.dataset.rise !== undefined) watcher.observe(node);
          look(node);
        }
      }
    });
    news.observe(document.body, { childList: true, subtree: true });
    return () => {
      watcher.disconnect();
      news.disconnect();
      document
        .querySelectorAll<HTMLElement>("[data-wait]")
        .forEach((one) => delete one.dataset.wait);
    };
  }, []);
}
