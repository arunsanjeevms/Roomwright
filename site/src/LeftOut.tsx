import { Icon } from "./Icon";
import { Title } from "./Title";

const missing: [what: string, why: string][] = [
  ["Keystroke logging", "It collects passwords and private messages, whoever asked for it."],
  [
    "Hidden installation",
    "Students can always see that Roomwright is there, and it uninstalls like any other program.",
  ],
  [
    "Cameras and microphones",
    "The console can’t switch them on. Nobody is heard before they accept a call, and once cameras arrive, students start their own.",
  ],
  ["Collecting passwords", "No saved Wi-Fi keys, no mail profiles and no signing in as a student."],
  [
    "Switching off Windows security",
    "Administrator prompts and warnings stay as Windows shows them.",
  ],
];

export function LeftOut() {
  return (
    <section className="left-out" aria-labelledby="left-out-title">
      <div className="heading">
        <Title id="left-out-title" text="Left out on purpose" />
        <p data-rise>
          Classroom software often comes with more than a teacher should have. You won’t find these
          here, not even as a setting.
        </p>
      </div>
      <ul>
        {missing.map(([what, why]) => (
          <li key={what} data-rise="stamp">
            <Icon name="close" size={20} />
            <p>
              <strong>{what}</strong> {why}
            </p>
          </li>
        ))}
      </ul>
    </section>
  );
}
