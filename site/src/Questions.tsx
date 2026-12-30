import type { ReactNode } from "react";

import { Title } from "./Title";
import { GUIDE, REPOSITORY } from "./links";

const questions: [question: string, answer: ReactNode][] = [
  [
    "Can I use it with my class now?",
    <>
      Not for a lesson that has to go well. Everything is tested with made-up students, and the
      program for student PCs has been installed, used and removed on real Windows 11 and Windows
      Server. But no school has used it yet, and nobody independent has reviewed how secure it is.
      Start with the practice class and one spare PC.
    </>,
  ],
  [
    "How do I set up the student PCs?",
    <>
      The console makes an enrolment file. Put it on a USB stick beside the installer, choose
      “Students” on each PC, and it turns up in your room by itself. For a whole lab, the same
      installer runs from Group Policy or Intune without a window.{" "}
      <a href={`${GUIDE}#set-up-a-student-pc`}>The guide has the steps.</a>
    </>,
  ],
  [
    "Windows warns me about the download. Why?",
    <>
      The installer isn’t signed with a certificate yet, so Windows doesn’t know who made it. The
      release page lists the file’s SHA-256 checksum, and you can build the same program from the
      source.
    </>,
  ],
  [
    "Can students be watched without knowing?",
    <>
      No. The icon near the clock and the banner are part of the student program, and the console
      has no command that hides them. There is no hidden installation either.
    </>,
  ],
  [
    "Does it need the internet?",
    <>
      No. It works on the lab’s own network, with no account and no server of ours. Teachers can
      reach PCs in another building over your VPN.
    </>,
  ],
  [
    "What about Macs, Chromebooks and tablets?",
    <>Roomwright is for Windows 10 and 11. There are no plans for other systems at the moment.</>,
  ],
  [
    "How can I help?",
    <>
      Try the practice class and <a href={`${REPOSITORY}/issues`}>say what is confusing</a>. If you
      run a lab, tell us which jobs matter most to you. If you write Rust, the source is open.
    </>,
  ],
];

export function Questions() {
  return (
    <section className="questions" aria-labelledby="questions-title">
      <Title id="questions-title" text="Questions people ask" />
      <div>
        {questions.map(([question, answer]) => (
          <details key={question} data-rise>
            <summary>{question}</summary>
            <p>{answer}</p>
          </details>
        ))}
      </div>
    </section>
  );
}
