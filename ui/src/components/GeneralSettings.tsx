import { useEffect, useState } from "react";
import { setPreferences, usePreferences, useSystemReducesMotion, type MotionMode } from "../preferences";
import type { Node } from "../types";
import { changeFontScale, DEFAULT_FONT_SCALE, MAX_FONT_SCALE, MIN_FONT_SCALE } from "../useFontScale";
import { MacosPermissionsCard } from "./MacosPermissionsCard";
import { Block, Card, FIELD, OutcomeText, Row, Segmented, Switch, useJob } from "./SettingsParts";

const STEP =
  "grid size-6 place-items-center rounded-md text-muted hover:bg-line hover:text-text disabled:pointer-events-none disabled:opacity-40";

interface Props {
  /** The Main Host comes first. */
  nodes: Node[];
  online: boolean;
  onSetMainHost: (nodeId: string) => Promise<void>;
}

export function GeneralSettings({ nodes, online, onSetMainHost }: Props) {
  const { defaultHostId, density, motion, compact, fontScale } = usePreferences();
  const systemReduces = useSystemReducesMotion();
  const { working, outcome, run } = useJob<"main">();
  const [pending, setPending] = useState("");
  const mainId = nodes.find((n) => n.is_main_host)?.id ?? "";

  // Older versions kept a default apart from the Main Host. Forms would still
  // follow it, although the Main Host is what is shown here.
  useEffect(() => {
    if (mainId && defaultHostId) setPreferences({ defaultHostId: "" });
  }, [mainId, defaultHostId]);

  const choose = (node: Node) => {
    setPending(node.id);
    void run("main", async () => {
      if (node.mode === "offline") {
        throw new Error(`${node.name} 서버가 오프라인이라 기본 호스트로 지정할 수 없습니다.`);
      }
      // Also resets the saved default, so that forms follow the new Main Host.
      await onSetMainHost(node.id);
    });
  };

  return (
    <>
      <Card title="작업">
        <Row
          title="기본 호스트"
          hint="허브 중앙의 Main Host입니다. 새 프로젝트, 파일 전송, 자동화를 만들 때도 먼저 선택됩니다."
        >
          <select
            aria-label="기본 호스트"
            value={working ? pending : mainId}
            disabled={!online || working !== undefined || nodes.length === 0}
            onChange={(e) => {
              const node = nodes.find((n) => n.id === e.target.value);
              if (node) choose(node);
            }}
            className={`${FIELD} max-w-56`}
          >
            {!mainId && <option value="">지정 안 됨</option>}
            {nodes.map((n) => (
              <option key={n.id} value={n.id}>
                {n.name}
                {n.mode === "offline" && " (오프라인)"}
              </option>
            ))}
          </select>
        </Row>
        {outcome && (
          <Block>
            <OutcomeText outcome={outcome} />
          </Block>
        )}
      </Card>
      <Card title="화면" hint="이 컴퓨터에만 저장됩니다.">
        <Row title="허브 입자 밀도" hint="낮출수록 그래픽 부하와 배터리 사용이 줄어듭니다.">
          <Segmented
            label="허브 입자 밀도"
            value={density}
            options={[
              ["low", "낮음"],
              ["normal", "보통"],
              ["high", "높음"],
            ]}
            onChange={(value) => setPreferences({ density: value })}
          />
        </Row>
        <Row
          title="모션"
          hint={
            motion === "system" && systemReduces ? (
              <span className="text-amber-300">
                시스템이 애니메이션을 줄이도록 설정되어 허브와 작업 표시가 멈춰 있습니다(Windows: 설정 → 접근성 →
                시각 효과 → 애니메이션 효과). 여기서 &lsquo;켜기&rsquo;를 고르면 앱에서는 움직입니다.
              </span>
            ) : (
              "끄면 허브가 정지 화면이 되고 전환 효과가 사라집니다. 시스템 설정은 OS의 애니메이션 줄이기를 따릅니다."
            )
          }
        >
          <Segmented<MotionMode>
            label="모션"
            value={motion}
            options={[
              ["system", "시스템 설정"],
              ["on", "켜기"],
              ["off", "끄기"],
            ]}
            onChange={(value) => setPreferences({ motion: value })}
          />
        </Row>
        <Row title="텍스트 크기" hint="화면의 글자 크기를 조절합니다. 단축키: ⌘+ / ⌘- / ⌘0">
          <div role="group" aria-label="텍스트 크기" className="flex shrink-0 items-center gap-2">
            {fontScale !== DEFAULT_FONT_SCALE && (
              <button
                type="button"
                onClick={() => setPreferences({ fontScale: DEFAULT_FONT_SCALE })}
                className="rounded-md px-2 text-xs leading-6 text-muted hover:text-text"
              >
                초기화
              </button>
            )}
            <div className="flex items-center rounded-lg border border-line bg-panel p-0.5">
              <button
                type="button"
                aria-label="텍스트 작게"
                disabled={fontScale <= MIN_FONT_SCALE}
                onClick={() => setPreferences({ fontScale: changeFontScale(fontScale, "down") })}
                className={STEP}
              >
                −
              </button>
              <output className="min-w-11 text-center text-xs tabular-nums">{fontScale}%</output>
              <button
                type="button"
                aria-label="텍스트 크게"
                disabled={fontScale >= MAX_FONT_SCALE}
                onClick={() => setPreferences({ fontScale: changeFontScale(fontScale, "up") })}
                className={STEP}
              >
                +
              </button>
            </div>
          </div>
        </Row>
        <Row title="컴팩트 모드" hint="글자와 간격을 줄여 한 화면에 더 많이 표시합니다.">
          <Switch label="컴팩트 모드" checked={compact} onChange={(value) => setPreferences({ compact: value })} />
        </Row>
      </Card>
      <MacosPermissionsCard />
    </>
  );
}
