import { useEffect, useId, useRef, useState } from "react";
import { checkMacosPermissions } from "../macosPermissions";
import { getPreferences, setPreferences, usePreferences } from "../preferences";
import { MacosPermissionsCard } from "./MacosPermissionsCard";
import { BUTTON, PRIMARY } from "./SettingsParts";

/** Offers the macOS permissions once, at the first start without full disk access. */
export function PermissionsOnboarding() {
  const { permissionsOnboardingDismissed } = usePreferences();
  // Decided at the start only: granting the access must not close the dialog.
  const [needed, setNeeded] = useState(false);
  useEffect(() => {
    if (getPreferences().permissionsOnboardingDismissed) return;
    checkMacosPermissions().then(
      (found) => setNeeded(found !== null && !found.full_disk_access),
      () => {}, // The settings tell what is wrong.
    );
  }, []);
  return needed && !permissionsOnboardingDismissed ? <OnboardingDialog /> : null;
}

const dismiss = () => setPreferences({ permissionsOnboardingDismissed: true });

function OnboardingDialog() {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  useEffect(() => {
    const el = dialog.current!;
    if (!el.open) el.showModal();
  }, []);

  return (
    <dialog
      ref={dialog}
      aria-labelledby={titleId}
      className="modal modal-wide"
      // Nothing typed here may reach the window's own shortcuts.
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        dismiss();
      }}
    >
      <header className="px-5 pt-4 pb-1">
        <h2 id={titleId} className="text-[15px] font-semibold">
          초기 권한 설정
        </h2>
      </header>
      <div className="max-h-[65vh] space-y-3 overflow-y-auto px-5 py-3">
        <MacosPermissionsCard />
        <p className="px-1 text-xs text-muted">
          지금 설정하지 않아도 나중에 [설정 → 일반]에서 언제든 변경할 수 있습니다.
        </p>
      </div>
      <footer className="flex items-center justify-end gap-2 border-t border-line px-5 py-3">
        <button type="button" onClick={dismiss} className={BUTTON}>
          나중에 설정
        </button>
        <button type="button" onClick={dismiss} className={PRIMARY}>
          완료
        </button>
      </footer>
    </dialog>
  );
}
