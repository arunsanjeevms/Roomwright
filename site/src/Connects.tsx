import { Icon } from "./Icon";
import { Title } from "./Title";
import { useSeen } from "./hooks";

const facts: [title: string, text: string][] = [
  [
    "Only PCs you enrolled",
    "The console makes an enrolment file, and an administrator installs it on each student PC. From then on both sides accept only each other’s keys. There is no class password to leak.",
  ],
  [
    "Encrypted, always",
    "Every connection uses the Noise protocol, with keys checked on both ends. There is no unencrypted mode to switch on by accident.",
  ],
  [
    "Your network, not ours",
    "The console talks straight to the student PCs, over the lab’s network or a VPN. You need no account with us, and nothing reports back to us. Recordings only leave the school if you connect a storage of its own.",
  ],
  [
    "Written down on both sides",
    "Each thing a teacher does is logged on the console and on the student PC, with who, when and whether it worked.",
  ],
];

export function Connects() {
  const [ref, seen] = useSeen<HTMLDivElement>();
  return (
    <section className="connects" aria-labelledby="connects-title">
      <div className="heading">
        <Title id="connects-title" text="How a console reaches a screen" />
      </div>
      <div className="wire" ref={ref} data-on={seen}>
        <div className="stop">
          <Icon name="plan" size={26} />
          <strong>Console</strong>
          <span>On the teacher’s PC. It holds the plan and the keys.</span>
        </div>
        <div className="cable" aria-hidden="true">
          <span>encrypted</span>
          <i />
          <i />
          <i />
        </div>
        <div className="stop">
          <Icon name="protected" size={26} />
          <strong>Service</strong>
          <span>On the student PC. It checks the key and the teacher’s role.</span>
        </div>
        <div className="cable inside" aria-hidden="true">
          <span>inside the PC</span>
          <i />
          <i />
        </div>
        <div className="stop">
          <Icon name="look" size={26} />
          <strong>Agent</strong>
          <span>At the student’s desk. It shows the banner and takes the picture.</span>
        </div>
      </div>
      <dl className="facts">
        {facts.map(([title, text]) => (
          <div key={title} data-rise>
            <dt>{title}</dt>
            <dd>{text}</dd>
          </div>
        ))}
      </dl>
    </section>
  );
}
