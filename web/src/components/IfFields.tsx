import type { FlowTest } from "../gen";
import { Field, Input, Select } from "./ui";

export interface IfTest {
  value: string;
  test: FlowTest;
  pattern: string;
}

const testOf = (v: string): FlowTest => (v === "matches" ? "matches" : v === "empty" ? "empty" : "contains");

/** An If step's fields, the same in workflows and automations: the text, its test, what to look for. */
/** `gate`: a Require gate's, which doesn't go on by Yes or No. */
export function IfFields({ id, value, onChange, valueHint, gate }: { id: string; value: IfTest; onChange: (v: IfTest) => void; valueHint: string; gate?: boolean }) {
  return (
    <>
      <Field label="Text" htmlFor={`${id}-value`} hint={valueHint}>
        <Input id={`${id}-value`} value={value.value} onChange={(e) => onChange({ ...value, value: e.target.value })} className="font-mono" spellCheck={false} />
      </Field>
      <Field label="Test" htmlFor={`${id}-test`}>
        <Select id={`${id}-test`} value={value.test} onChange={(e) => onChange({ ...value, test: testOf(e.target.value) })}>
          <option value="contains">Contains</option>
          <option value="matches">Matches a regular expression</option>
          <option value="empty">Is empty</option>
        </Select>
      </Field>
      {value.test !== "empty" && (
        <Field
          label={value.test === "matches" ? "Regular expression" : "Contains"}
          htmlFor={`${id}-pattern`}
          hint={value.test === "matches" ? "e.g. ^(FAIL|ERROR) or \\bflaky\\b; matched anywhere in the text." : "In any case."}
        >
          <Input id={`${id}-pattern`} value={value.pattern} onChange={(e) => onChange({ ...value, pattern: e.target.value })} className="font-mono" spellCheck={false} required />
        </Field>
      )}
      {!gate && <p className="text-[12px] text-subtle">It goes on by Yes when the text passes the test, else by No, passing on what it got.</p>}
    </>
  );
}
