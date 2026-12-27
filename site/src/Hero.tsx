import { Icon } from "./Icon";
import { Room } from "./Room";
import { DOWNLOAD, REPOSITORY } from "./links";
import { release } from "./measured";

export function Hero() {
  return (
    <section className="hero" aria-labelledby="hero-title">
      <div className="hero-words">
        <h1 id="hero-title">
          <span>See the whole room. </span>
          <span>Help one student.</span>
        </h1>
        <p className="lead">
          Roomwright shows a teacher every student PC in a computer lab, laid out the way the room
          really is. It runs on your own network, it is free and open source, and every program in
          it is written in Rust.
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
        <p className="fine">
          RoomwrightSetup.exe, version {release.version}, {release.size}, for 64-bit Windows 10 and
          11 (tested on 11). It installs the teacher console with a practice class of 24 made-up
          students. The student program is still being tested, so{" "}
          <a href="#today">it isn’t ready for a real class yet</a>.
        </p>
      </div>
      <Room />
    </section>
  );
}
