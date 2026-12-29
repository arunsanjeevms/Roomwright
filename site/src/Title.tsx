import { type CSSProperties, Fragment } from "react";

/** A heading whose words come in one after the other. */
export function Title({
  as: Tag = "h2",
  id,
  text,
}: {
  as?: "h2" | "h3";
  id?: string;
  text: string;
}) {
  return (
    <Tag id={id} data-rise="words">
      <Words text={text} />
    </Tag>
  );
}

export function Words({ text, from = 0 }: { text: string; from?: number }) {
  return text.split(" ").map((word, index) => (
    <Fragment key={index}>
      {index > 0 && " "}
      <span className="word" style={{ "--word": from + index } as CSSProperties}>
        {word}
      </span>
    </Fragment>
  ));
}
