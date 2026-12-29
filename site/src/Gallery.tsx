import { useAlbum } from "./Album";
import { Icon } from "./Icon";
import type { Picture } from "./pictures";

type Place = "lone" | "lead" | "half" | "third" | "quarter";

/** From here on, a chapter has rows of four instead of three. */
const MANY = 12;

/** Every row is full: larger pictures take up what the rows would leave over. */
function places(total: number): Place[] {
  if (total === 1) return ["lone"];
  const inRow = total < MANY ? 3 : 4;
  const usual: Place = inRow === 3 ? "third" : "quarter";
  const first: Place[] = [];
  const last: Place[] = [];
  const many = (count: number, place: Place) => Array.from({ length: count }, () => place);
  if (inRow === 3) {
    // Two thirds stand on top of each other beside the largest one.
    if (total % 3 === 2) first.push(...many(2, "half"));
    else first.push("lead", ...many(2, "third"));
    if (total % 3 === 1) last.push(...many(4, "quarter"));
  } else {
    if (total % 4 === 2) first.push(...many(2, "half"));
    else if (total % 4 === 3) first.push(...many(3, "third"));
    // And here four quarters do.
    else first.push("lead", ...many(4, "quarter"));
    if (total % 4 === 0) last.push(...many(3, "third"));
  }
  return [...first, ...many(total - first.length - last.length, usual), ...last];
}

export function Gallery({ pictures, of }: { pictures: Picture[]; of: string }) {
  const open = useAlbum();
  const place = places(pictures.length);
  return (
    <ul className="gallery" data-many={pictures.length >= MANY} aria-label={`Screenshots: ${of}`}>
      {pictures.map((picture, index) => (
        <li key={picture.file} className={place[index]} data-rise="deal">
          {/* A link, so that it also works without scripts, or in another tab. */}
          <a
            href={picture.light.large}
            data-picture={picture.file}
            onClick={(event) => {
              if (event.ctrlKey || event.metaKey || event.shiftKey) return;
              event.preventDefault();
              open(picture.file, event.currentTarget.querySelector("img"));
            }}
          >
            <span className="gallery-frame">
              <Small picture={picture} />
              <span className="gallery-look">
                <Icon name="look" size={20} />
              </span>
            </span>
            <span className="gallery-title">{picture.title}</span>
            {place[index] === "lead" && <span className="gallery-text">{picture.alt}</span>}
          </a>
        </li>
      ))}
    </ul>
  );
}

/** Its best part, in the colours this visitor prefers. */
function Small({ picture }: { picture: Picture }) {
  return (
    <picture>
      {picture.dark && <source media="(prefers-color-scheme: dark)" srcSet={picture.dark.small} />}
      <img src={picture.light.small} width={640} height={400} loading="lazy" alt="" />
    </picture>
  );
}
