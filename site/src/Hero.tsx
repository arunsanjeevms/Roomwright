import { Icon } from "./Icon";
import { Room } from "./Room";
import { Words } from "./Title";
import { DOWNLOAD, REPOSITORY } from "./links";
import { release } from "./measured";

export function Hero() {
  return (
    <section className="hero" aria-labelledby="hero-title">
      <div className="hero-words">
        <h1 id="hero-title">
          <span className="line">
            <Words text="See the whole room." />{" "}
          </span>
          <span className="line">
            <Words text="Help one student." from={4} />
          </span>
        </h1>
        <p className="lead">
          Roomwright shows a teacher every student PC in a computer lab, laid out the way the room
          really is. It runs on your own network, and it is free and open source.
        </p>
        <a className="made-in" href="#rust">
          <Icon name="crab" size={34} />
          <span>
            <strong>Built completely in Rust</strong>
            Fast, light on old lab PCs, and memory-safe
          </span>
        </a>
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
        <p className="fine">
          RoomwrightSetup.exe, version {release.version}, {release.size}, for 64-bit Windows 10 and
          11 (tested on 11). It has the teacher console with a practice class of 24 made-up
          students, and the program for student PCs. That one hasn’t been used in a real lab yet, so{" "}
          <a href="#questions-title">try it on one spare PC first</a>.
        </p>
      </div>
      <Room />
    </section>
  );
}
