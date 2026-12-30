import { useState } from "react";

import { Count } from "./Count";
import { Icon } from "./Icon";
import { Title } from "./Title";
import { useSeen } from "./hooks";
import { COMPARED, DOWNLOAD, LICENCE } from "./links";

/** One-time licences for a local network, as listed on the day below. */
const CHECKED = "27 December 2026";
const sizes: { name: string; covers: string; price: number }[] = [
  { name: "5 PCs", covers: "for 5 computers", price: 299.95 },
  { name: "10 PCs", covers: "for 10 computers", price: 499.95 },
  { name: "25 PCs", covers: "for 25 computers", price: 1199.95 },
  { name: "One school", covers: "for one school in one building", price: 2499.95 },
  { name: "A district", covers: "for a school district", price: 5999.95 },
];

const dollars = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" });

const included = [
  "Every feature. There is no paid edition",
  "As many PCs, rooms and teachers as you have",
  "The complete source, to read, change and share under the GPL",
  "No account, no trial period and no advertising",
];

export function Pricing() {
  const [size, setSize] = useState(2);
  const [ref, seen] = useSeen<HTMLDivElement>();
  const chosen = sizes[size]!;
  return (
    <section className="pricing" id="pricing" aria-labelledby="pricing-title">
      <div className="heading">
        <Title id="pricing-title" text="It costs nothing, for any number of PCs" />
        <p data-rise>
          Choose the size of your lab to see what a licence for the same job sells for.
        </p>
      </div>
      <fieldset className="sizes">
        <legend className="hidden">Size of your lab</legend>
        {sizes.map(({ name }, index) => (
          <label key={name} data-rise>
            <input
              type="radio"
              name="size"
              checked={index === size}
              onChange={() => setSize(index)}
            />
            <span>{name}</span>
          </label>
        ))}
      </fieldset>
      <div className="prices" ref={ref} data-on={seen}>
        <div className="price theirs">
          <h3>Classroom Spy Pro</h3>
          <p className="amount">
            <s key={chosen.name}>
              <span className="hidden">Not </span>
              <Count to={chosen.price} words={dollars.format} />
            </s>
          </p>
          <p>One-time licence {chosen.covers}</p>
        </div>
        <div className="price ours">
          <h3>Roomwright</h3>
          <p className="amount">Free</p>
          <ul>
            {included.map((line) => (
              <li key={line} data-rise="stamp">
                <Icon name="check" size={18} />
                {line}
              </li>
            ))}
          </ul>
          <a className="button primary" href={DOWNLOAD}>
            <Icon name="download" />
            Download for Windows
          </a>
        </div>
      </div>
      <p className="fine">
        Prices are from <a href={COMPARED}>the vendor’s order page</a> on {CHECKED}, in US dollars.
        Classroom Spy Pro is another company’s product, and Roomwright isn’t connected with it. To
        be fair to them: theirs is finished and supported, while Roomwright is version 0.3.{" "}
        <a href={LICENCE}>Read Roomwright’s licence</a>.
      </p>
    </section>
  );
}
