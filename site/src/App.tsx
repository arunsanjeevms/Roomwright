import { Connects } from "./Connects";
import { Features } from "./Features";
import { Hero } from "./Hero";
import { Icon } from "./Icon";
import { LeftOut } from "./LeftOut";
import { Missing } from "./Missing";
import { Pricing } from "./Pricing";
import { Questions } from "./Questions";
import { Speed } from "./Speed";
import { Student } from "./Student";
import { Tour } from "./Tour";
import { DOWNLOAD, LICENCE, REPOSITORY } from "./links";

export function App() {
  return (
    <>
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
          <a href="#rust">Rust</a>
          <a href="#pricing">Pricing</a>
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
          <h2 id="last-title">Try it with a class that can’t complain</h2>
          <p>
            Install the console, open the practice class, and 24 made-up students take their seats.
            Nothing leaves your PC.
          </p>
          <div className="actions">
            <a className="button primary" href={DOWNLOAD}>
              <Icon name="download" />
              Download for Windows
            </a>
            <a className="button" href={REPOSITORY}>
              <Icon name="source" />
              Source on GitHub
            </a>
          </div>
        </section>
      </main>
      <footer>
        <p>
          Roomwright is free software under the <a href={LICENCE}>GNU General Public License</a>,
          version 3 or later. Use it only on PCs that you or your school own, and tell the people
          who use them.
        </p>
        <p>
          Roomwright is written in <a href="https://rust-lang.org">Rust</a>, and its windows are
          made with <a href="https://slint.dev">Slint</a>. The lettering is Atkinson Hyperlegible
          Next, made for readers with low vision. This page sets no cookies and counts no visitors.
        </p>
      </footer>
    </>
  );
}
