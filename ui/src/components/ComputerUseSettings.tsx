import { useState } from "react";
import { OS_NAMES, hasGui, type Node } from "../types";
import { Card, Empty, Guide, Row, Switch } from "./SettingsParts";

interface Props {
  nodes: Node[];
  online: boolean;
  onComputerUse: (nodeId: string, enabled: boolean) => Promise<void>;
}

export function ComputerUseSettings({ nodes, online, onComputerUse }: Props) {
  const [pending, setPending] = useState<ReadonlySet<string>>(new Set());
  const [errors, setErrors] = useState<Record<string, string>>({});
  const machines = nodes.filter(hasGui);
  const headless = nodes.length - machines.length;

  const toggle = async (id: string, enabled: boolean) => {
    setPending((all) => new Set(all).add(id));
    setErrors(({ [id]: _, ...others }) => others);
    try {
      await onComputerUse(id, enabled);
    } catch (e) {
      setErrors((all) => ({ ...all, [id]: (e as Error).message }));
    } finally {
      setPending((all) => new Set([...all].filter((other) => other !== id)));
    }
  };

  return (
    <>
      <Card
        title="허용할 컴퓨터"
        keywords="gui 화면 마우스 키보드 computer use"
        hint={`켜면 AI가 그 컴퓨터의 화면을 보고 마우스와 키보드를 조작합니다.${headless > 0 ? ` 화면이 없는 서버 ${headless}대는 표시하지 않습니다.` : ""}`}
      >
        {machines.length === 0 ? (
          <Empty>{online ? "화면이 있는 서버가 없습니다." : "서버에 연결되면 표시됩니다."}</Empty>
        ) : (
          machines.map((node) => (
            <Row
              key={node.id}
              title={node.name}
              hint={
                <>
                  {OS_NAMES[node.os]}
                  {node.is_main_host && " · Main Host"}
                  {node.mode === "offline" && " · 오프라인"}
                  {errors[node.id] && (
                    <span role="alert" className="selectable block text-danger">
                      {errors[node.id]}
                    </span>
                  )}
                </>
              }
            >
              <Switch
                label={`${node.name} 컴퓨터 사용`}
                checked={node.computer_use_enabled ?? false}
                disabled={!online || pending.has(node.id)}
                onChange={(enabled) => void toggle(node.id, enabled)}
              />
            </Row>
          ))
        )}
      </Card>
      <Card title="kame computer" keywords="터미널 명령 cli 가이드" hint="터미널이나 AI CLI에서 같은 기능을 명령으로 사용합니다.">
        <Guide
          commands={[
            ["kame computer screenshot", "화면을 PNG로 저장"],
            ["kame computer windows", "열린 창 목록"],
            ["kame computer click 640 400", "좌표 클릭"],
            ['kame computer type "안녕하세요"', "글자 입력"],
            ["kame computer hotkey cmd shift t", "단축키 입력"],
            ["kame computer --node 노드 screenshot", "다른 서버에서 실행"],
          ]}
        />
      </Card>
    </>
  );
}
