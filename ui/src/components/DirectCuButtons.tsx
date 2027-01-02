import { setPreferences, usePreferences } from "../preferences";

export function DirectCuButtons() {
  const { directCuEnabled, directCuFocus } = usePreferences();
  const style = "shrink-0 rounded-full border border-line px-2 py-0.5 text-xs whitespace-nowrap hover:bg-raised aria-pressed:border-shell/50 aria-pressed:bg-shell/10 aria-pressed:text-shell";
  return (
    <>
      <button type="button" className={style} aria-pressed={directCuEnabled}
        title="마이크로 이 컴퓨터 직접 조작"
        onClick={() => setPreferences({ directCuEnabled: !directCuEnabled })}>음성 조작</button>
      {directCuEnabled && (
        <button type="button" className={style} aria-pressed={directCuFocus}
          title="모든 발화를 컴퓨터 조작 명령으로 사용"
          onClick={() => setPreferences({ directCuFocus: !directCuFocus })}>집중</button>
      )}
    </>
  );
}
