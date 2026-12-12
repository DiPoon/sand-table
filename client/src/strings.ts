// Every string the player sees. Code, comments and identifiers stay English.

import type { Tool } from "./ops";
import { ArmyNotice, ErrorCode, Execution, ExecutionMode, MatchPhase, RejectReason } from "./gen/sandtable/v1/sandtable_pb";

/** Tick → "N일차 HH시". One tick is one hour of game time; day 1 starts at tick 0. */
export function clock(tick: number): string {
  const t = Math.max(0, tick);
  const day = Math.floor(t / 24) + 1;
  const hour = t % 24;
  return `${day}일차 ${String(hour).padStart(2, "0")}시`;
}

export const S = {
  appTitle: "sandtable",

  // Join screen
  joinHeading: "참가",
  playerName: "이름",
  playerNamePlaceholder: "플레이어 이름",
  chooseFaction: "진영 선택",
  join: "참가하기",
  joining: "접속 중…",
  takenBy: (name: string) => `${name} 사용 중`,
  free: "비어 있음",
  matchLine: (id: string, phase: string, tick: number) => `방 ${id} · ${phase} · ${clock(tick)}`,
  loadingMatch: "방 정보를 불러오는 중…",
  matchLoadFailed: "방 정보를 불러오지 못했습니다. 서버가 켜져 있는지 확인하세요.",
  retry: "다시 시도",
  nameRequired: "이름을 입력하세요.",
  factionRequired: "진영을 고르세요.",

  phase: {
    [MatchPhase.UNSPECIFIED]: "알 수 없음",
    [MatchPhase.LOBBY]: "대기실",
    [MatchPhase.RUNNING]: "진행 중",
  } as Record<MatchPhase, string>,

  // Lobby
  lobbyHeading: "대기실",
  lobbyWaiting: "호스트가 게임을 시작하기를 기다리는 중입니다.",
  lobbyHostHint: "모두 모이면 시작하세요.",
  start: "시작",
  host: "호스트",
  you: "나",

  // Top bar
  pause: "일시정지",
  resume: "재개",
  paused: "일시정지됨",
  speed: "배속",
  speedHostOnly: "배속은 호스트만 바꿀 수 있습니다",
  players: "참가자",
  leave: "나가기",
  conn: {
    connecting: "연결 중…",
    open: "연결됨",
    closed: "연결 끊김",
  },
  reconnecting: "서버와 연결이 끊겼습니다. 2초마다 다시 연결합니다…",

  // Map modes
  mapMode: "지도",
  modes: { political: "정치", terrain: "지형", states: "주" } as Record<"political" | "terrain" | "states", string>,

  // Panels
  province: "프로빈스",
  state: "주",
  victoryPoints: "승점",
  supplyHub: "보급 허브",
  capitalOf: (faction: string) => `${faction}의 수도`,
  terrain: "지형",
  impassable: "통행 불가",
  controller: "통제",
  yes: "예",
  none: "없음",
  outOfSight: "시야 밖",
  inBattle: "전투 중",
  divisionsHere: "사단",
  division: "사단",
  unitType: "유형",
  strength: "병력",
  org: "조직력",
  reserve: "예비 병력",
  reserveHint: "진영의 예비 병력. 날이 바뀔 때 보급이 닿는 사단이 잃은 병력을 여기서 채운다",
  unitStats: "능력",
  statsLine: (attack: number, defense: number, speed: number) =>
    `공격 ${attack} · 방어 ${(defense / 10).toLocaleString("ko-KR")}% · 속도 ${speed}km/시`,
  supply: "보급",
  location: "위치",
  destination: "목적지",
  holding: "정지",
  retreating: "후퇴 중",
  attacking: (name: string) => `${name} 공격 중`,
  selectedCount: (n: number) => `사단 ${n}개 선택`,
  hintSelect: "왼쪽 클릭: 선택 · Shift: 추가 · 오른쪽 클릭: 이동/공격 · S: 명령 취소 · Space: 일시정지 · 1–5: 배속 · Esc: 해제",
  army: "군",
  post: "자리",
  planning: "계획 보너스",
  noArmy: "군 없음",

  // Army bar (docs/operations-plan.md section 5.14)
  armies: "군",
  armyDivisions: (n: number) => `사단 ${n}`,
  noCommander: "지휘관 없음",
  commander: "지휘관",
  delay: (ticks: number) => `명령 전달 ${ticks}틱`,
  executing: {
    [Execution.UNSPECIFIED]: "?",
    [Execution.HOLD]: "전선 지키기",
    [Execution.OFFENSIVE]: "공세",
    [Execution.FALLBACK]: "물러나기",
  } as Record<Execution, string>,
  executingPocket: "지역 점령",
  mode: "실행 방식",
  modes2: {
    [ExecutionMode.UNSPECIFIED]: "?",
    [ExecutionMode.CAREFUL]: "신중",
    [ExecutionMode.BALANCED]: "균형",
    [ExecutionMode.AGGRESSIVE]: "공격적",
  } as Record<ExecutionMode, string>,
  attack: "공세 시작",
  takePocket: "점령 시작",
  stopAttack: "공세 멈추기",
  cancelAll: "전부 취소",
  cancelAllHint: "이 군의 선과 명령을 모두 지운다. 명령 전달이 끝나면 사단이 모두 멈춘다",
  cancelOrders: "명령 취소",
  cancelOrdersHint: "고른 사단에 직접 내린 명령을 거둔다 (S). 군에 든 사단은 군의 자리로 돌아간다",
  notice: {
    [ArmyNotice.UNSPECIFIED]: "",
    [ArmyNotice.STOPPED_LINE_CUT]: "공세 취소됨: 끝이 떨어짐",
    [ArmyNotice.WAITING_NOT_TRAPPED]: "갇히기를 기다림",
    [ArmyNotice.STOPPED_REOPENED]: "공세 취소됨: 땅이 다시 열림",
    [ArmyNotice.WAITING_LINE_NOT_READY]: "다른 공세를 기다림",
    [ArmyNotice.STOPPED_CUT_OFF]: "공세 취소됨: 남은 땅에 닿을 수 없음",
    [ArmyNotice.STOPPED_UNTRAPPABLE]: "공세 취소됨: 갇히지 않게 됨",
  } as Record<ArmyNotice, string>,
  waitingOn: (armies: string) => `${armies}의 공세를 기다림`,
  noticeToast: {
    [ArmyNotice.UNSPECIFIED]: (army: string) => army,
    [ArmyNotice.STOPPED_LINE_CUT]: (army: string) =>
      `${army}: 공세선의 끝이 전선이나 지도의 끝과 떨어져 계획이 틀어졌습니다. 공세를 멈추고 걸어 둔 공세선과 지역 점령을 모두 취소했습니다. 전선은 지킵니다.`,
    [ArmyNotice.WAITING_NOT_TRAPPED]: (army: string) => `${army}: 지목한 땅이 아직 갇히지 않아, 전선을 지키며 기다립니다`,
    [ArmyNotice.STOPPED_REOPENED]: (army: string) =>
      `${army}: 점령하던 땅이 다시 적의 본토와 이어져 계획이 틀어졌습니다. 공세를 멈추고 걸어 둔 공세선과 지역 점령을 모두 취소했습니다. 전선은 지킵니다.`,
    [ArmyNotice.WAITING_LINE_NOT_READY]: (army: string) =>
      `${army}: 공세선의 끝이 다른 군이 아직 차지하지 않은 땅에 닿아 있어, 전선을 지키며 기다립니다`,
    [ArmyNotice.STOPPED_CUT_OFF]: (army: string) =>
      `${army}: 남은 땅이 우리 땅과 맞닿지 않아 칠 수 없습니다. 공세를 멈추고 걸어 둔 공세선과 지역 점령을 모두 취소했습니다. 전선은 지킵니다.`,
    [ArmyNotice.STOPPED_UNTRAPPABLE]: (army: string) =>
      `${army}: 기다리던 땅이 걸어 둔 공세가 다 끝나도 갇히지 않게 되어 계획이 틀어졌습니다. 공세를 멈추고 걸어 둔 공세선과 지역 점령을 모두 취소했습니다. 전선은 지킵니다.`,
  } as Record<ArmyNotice, (army: string) => string>,
  fallBack: "물러나기",
  hold: "전선 지키기",
  tools: "도구",
  tool: {
    front: "전선",
    offensive: "공세선",
    pocket: "지역 점령",
    fallback: "물러날 선",
    erase: "지우기",
  } as Record<Tool, string>,
  toolKeys: { front: "F", offensive: "G", pocket: "R", fallback: "B", erase: "X" } as Record<Tool, string>,
  chain: "잇기",
  chainHint: "켜면 공세선을 마지막 단계 뒤에 잇는다 (Shift도 같다)",
  hintTool: {
    front: "국경을 따라 끌어 전선을 긋는다 · 전선 위에서 시작하거나 Shift: 더하기 · Esc: 도구 끄기",
    offensive:
      "끝을 전선이나 지도의 끝에 닿게 · 갔다가 돌아오면 좁은 길 · 새 선은 마지막 단계를 대신한다 · 잇기나 Shift: 뒤에 잇기 · Esc: 도구 끄기",
    pocket: "적의 땅을 누르면 이어진 덩어리를 모두 차지한다 · 걸어 둔 공세가 끝난 모습으로 본다 · Esc: 도구 끄기",
    fallback: "자기 영토에서 끌어 물러날 선을 긋는다 · Esc: 도구 끄기",
    erase: "전선 위를 끌면 그 칸이 빠진다 · 공세선, 지역 점령, 물러날 선을 누르면 지운다 · Esc: 도구 끄기",
  } as Record<Tool, string>,
  needFront: "공세선과 지역 점령은 전선이 있는 군만 걸 수 있습니다",
  openLine:
    "공세선이 전선이나 지도의 끝과 이어지지 않으면 공세가 끝난 뒤 전선이 끊깁니다. 선의 끝을 전선이나 걸어 둔 공세선이 차지할 땅, 지도의 끝에 닿게 그으세요.",
  openLineCoast:
    "공세가 끝난 뒤 전선이 끊깁니다. 선의 끝이 해안을 따라 우리 땅까지 이어지지 않습니다. 끝을 전선에 닿게 그으세요.",
  outOfReachShort: "닿을 수 없는 땅",
  unsettled:
    "다른 군에 보낸 명령이 아직 적용되지 않아, 이 땅이 끊길 땅인지 본토인지 정해지지 않았습니다. 적용된 뒤(멈춰 있으면 잠깐 재생한 뒤) 다시 지목하세요.",
  unsettledShort: "다른 군의 명령이 적용된 뒤에",
  stagesFull: "단계는 8개까지입니다",
  needArmy: "먼저 아래의 군 막대에서 군을 고르세요",
  lineTooLong: "선이 너무 깁니다. 선 하나에는 프로빈스를 256개까지 담을 수 있습니다",

  // Notifications
  commandRejected: (reason: string) => `명령 거부: ${reason}`,
  reject: {
    [RejectReason.UNSPECIFIED]: "알 수 없는 이유",
    [RejectReason.MALFORMED]: "명령을 해석할 수 없습니다",
    [RejectReason.NOT_YOUR_DIVISION]: "내 사단이 아닙니다",
    [RejectReason.DIVISION_RETREATING]: "후퇴 중인 사단입니다",
    [RejectReason.UNKNOWN_PROVINCE]: "없는 프로빈스입니다",
    [RejectReason.NO_PATH]: "그곳으로 가는 경로가 없습니다",
    [RejectReason.QUEUE_FULL]: "대기 중인 명령이 너무 많습니다",
    [RejectReason.MATCH_NOT_STARTED]: "게임이 아직 시작되지 않았습니다",
    [RejectReason.NOT_YOUR_ARMY]: "내 군이 아닙니다",
    [RejectReason.INVALID_LINE]: "선에 들어갈 수 없는 칸이 있거나 선이 끊겼습니다",
    [RejectReason.UNKNOWN_COMMANDER]: "없는 지휘관입니다",
    [RejectReason.OPEN_LINE]: "공세선의 끝이 전선이나 지도의 끝과 이어지지 않습니다",
    [RejectReason.NOT_TRAPPED]: "지목한 땅을 가둘 공세선이 없어졌습니다. 그 땅을 다시 지목하세요",
    [RejectReason.OUT_OF_REACH]: "우리 땅과 맞닿은 칸이 없어 칠 수 없는 땅입니다",
  } as Record<RejectReason, string>,
  error: {
    [ErrorCode.UNSPECIFIED]: "알 수 없는 오류",
    [ErrorCode.BAD_MESSAGE]: "서버가 메시지를 해석하지 못했습니다",
    [ErrorCode.UNSUPPORTED_VERSION]: "서버와 프로토콜 버전이 다릅니다",
    [ErrorCode.UNKNOWN_MATCH]: "없는 방입니다",
    [ErrorCode.UNKNOWN_FACTION]: "없는 진영입니다",
    [ErrorCode.FACTION_TAKEN]: "이미 다른 사람이 잡은 진영입니다",
    [ErrorCode.NOT_JOINED]: "참가하지 않은 연결입니다",
    [ErrorCode.NOT_HOST]: "호스트만 할 수 있습니다",
    [ErrorCode.INVALID_SPEED]: "배속은 1에서 5까지입니다",
    [ErrorCode.SLOW_CONSUMER]: "연결이 느려 서버가 끊었습니다",
    [ErrorCode.SERVER_SHUTDOWN]: "서버가 종료되었습니다",
  } as Record<ErrorCode, string>,
  destroyed: (name: string) => `${name} 소멸`,
};
