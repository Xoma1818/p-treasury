import "./withoutTransfersSwitch.css";

export function WithoutTransfersSwitch({ checked, onChange, title, testId, disabled, busy }: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  title: string;
  testId: string;
  disabled?: boolean;
  busy?: boolean;
}) {
  return (
    <button type="button" className="btn small without-transfers-switch" role="switch" aria-checked={checked}
      disabled={disabled} aria-busy={busy || undefined} aria-disabled={busy || undefined} title={title} data-testid={testId}
      onClick={() => { if (!busy) onChange(!checked); }}>
      <span className="switch" aria-hidden="true" /> Без переводов
    </button>
  );
}
