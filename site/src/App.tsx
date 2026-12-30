import type { CSSProperties } from "react";

import { AlbumOf, useAlbum } from "./Album";
import { Connects } from "./Connects";
import { Features } from "./Features";
import { Hero } from "./Hero";
import { Icon } from "./Icon";
import { LeftOut } from "./LeftOut";
import { Missing } from "./Missing";
import { Pricing } from "./Pricing";
import { Questions } from "./Questions";
import { Speed } from "./Speed";
import { Screen, type Work } from "./Screen";
import { Student } from "./Student";
import { Title } from "./Title";
import { Tour } from "./Tour";
import { DOWNLOAD, GUIDE, LICENCE, REPOSITORY } from "./links";
import { useRising } from "./motion";
import { pictures } from "./pictures";

const works: Work[] = ["essay", "web", "sheet", "drawing", "graph", "code"];
const SEATS = 24;

/** Where the button in the text says it: 24 students take their seats. */
function Seats() {
  return (
    <ul className="seats" aria-hidden="true">
      {Array.from({ length: SEATS }, (_, seat) => (
        <li key={seat} data-rise="seat" style={{ "--seat": seat } as CSSProperties}>
          <Screen work={works[(seat * 5 + Math.floor(seat / 6)) % works.length]!} />
        </li>
      ))}
    </ul>
  );
}

function ScreenshotsLink() {
  const open = useAlbum();
  return (
    <a
      href="#features"
      onClick={(event) => {
        event.preventDefault();
        open(pictures[0]!.file);
      }}
    >
      Screenshots
    </a>
  );
}

export function App() {
  useRising();
  return (
    <AlbumOf>
      <a className="skip" href="#main">
        Skip to the content
      </a>
      <header className="top">
        <a className="brand" href="#main">
          <Icon name="mark" size={26} />
          Roomwright
        </a>
        <nav aria-label="On this page">
          <a href="#features">Features</a>
          <ScreenshotsLink />
          <a href="#rust">Rust</a>
          <a href="#pricing">Pricing</a>
          <a href={GUIDE}>Guide</a>
          <a href={REPOSITORY}>GitHub</a>
          <a className="button primary small" href={DOWNLOAD}>
            Download
          </a>
        </nav>
      </header>
      <main id="main">
        <Hero />
        <Tour />
        <Student />
        <Missing />
        <Features />
        <LeftOut />
        <Speed />
        <Connects />
        <Pricing />
        <Questions />
        <section className="last" aria-labelledby="last-title">
          <Title id="last-title" text="Try it with a class that can’t complain" />
          <p data-rise>
            Install the console, open the practice class, and 24 made-up students take their seats.
            Nothing leaves your PC, and <a href={GUIDE}>the guide</a> shows you around.
          </p>
          <div className="actions" data-rise>
            <a className="button primary" href={DOWNLOAD}>
              <Icon name="download" />
              Download for Windows
            </a>
            <a className="button" href={REPOSITORY}>
              <Icon name="source" />
              Source on GitHub
            </a>
          </div>
          <Seats />
        </section>
      </main>
      <footer>
        <p data-rise>
          Roomwright is free software under the <a href={LICENCE}>GNU General Public License</a>,
          version 3 or later. Use it only on PCs that you or your school own, and tell the people
          who use them.
        </p>
        <p data-rise>
          Roomwright is written in <a href="https://rust-lang.org">Rust</a>, and its windows are
          made with <a href="https://slint.dev">Slint</a>. The lettering is Atkinson Hyperlegible
          Next, made for readers with low vision. This page sets no cookies and counts no visitors.
        </p>
      </footer>
    </AlbumOf>
  );
}
