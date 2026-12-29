const files = import.meta.glob<string>(["../../crates/rw-ui/ui/icons/*.svg", "./icons/*.svg"], {
  query: "?raw",
  import: "default",
  eager: true,
});

const icons = new Map(
  Object.entries(files).map(([path, svg]) => [
    path.replace(/^.*\/|\.svg$/g, ""),
    // The files are black so that the app can tint them. Here the text colour does.
    svg
      .replaceAll("#000", "currentColor")
      // As if every line were 1 long, so that all of them can be drawn in the same way.
      .replaceAll(/<(path|rect|circle)/g, '<$1 pathLength="1"'),
  ]),
);

/** One of the app's own icons, or one of the two that only this page needs. It says nothing by itself, so put words beside it. */
export function Icon({ name, size = 20 }: { name: string; size?: number }) {
  return (
    <span
      className="icon"
      aria-hidden="true"
      style={{ width: size, height: size }}
      dangerouslySetInnerHTML={{ __html: icons.get(name) ?? "" }}
    />
  );
}
