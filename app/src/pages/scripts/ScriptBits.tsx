import { Button, Input, Popconfirm, Segmented, Tag } from "antd";
import dayjs from "dayjs";
import { OUTCOME_LABELS } from "../../lib/labels";
import type { Script, ScriptOptions } from "../../lib/types";

type Pick = { id: string; label: string };

export const labelOf = (picks: Pick[], id: string) => picks.find((p) => p.id === id)?.label ?? id;

/** 一版现在的样子。`script` 有了就是写完存下来的；没有就还在写 */
export interface VersionActions {
  onCopy: (script: Script) => void;
  onFavorite: (script: Script) => void;
  onOutcome: (script: Script, outcome: string) => void;
  /** `text` 是 null 表示开始改，不是 null 表示改好了 */
  onEdit: (script: Script, text: string | null) => void;
  onDelete: (script: Script) => void;
  onRegenerate: (script: Script) => void;
  /** 正在改的那条 */
  editingId: number | null;
  editText: string;
  onEditChange: (text: string) => void;
  /** 历史记录里点了客户的名字：换成给这个人写 */
  onPickCustomer: (customerId: number) => void;
}

/** 正在写的那一版：字一个一个往外冒 */
export function DraftCard({
  angle, hint, text, started, why, warnings, streaming,
}: {
  angle: string;
  hint: string;
  text: string;
  started: boolean;
  why: string | null;
  warnings: string[];
  streaming: boolean;
}) {
  return (
    <article className="version-card" data-streaming={streaming ? "true" : undefined} aria-label={`${angle}，正在写`}>
      <header className="version-head">
        <b>{angle}</b>
        <span className="muted">{hint}</span>
      </header>
      <div className="version-text" aria-live="polite">
        {text || (started ? "" : <span className="muted">等着写…</span>)}
        {streaming && <i className="caret" aria-hidden />}
      </div>
      {why && <div className="version-note">重写过一版：{why}</div>}
      {warnings.length > 0 && (
        <ul className="version-warnings">
          {warnings.map((w) => (
            <li key={w}>提醒：{w}</li>
          ))}
        </ul>
      )}
    </article>
  );
}

/** 写好的一版：能复制、改、收藏、标效果。`compact` 是历史记录里的样子 */
export function VersionCard({
  script, options, compact, actions, note,
}: {
  script: Script;
  options: ScriptOptions;
  compact?: boolean;
  actions: VersionActions;
  /** 重写过的话，为什么重写 */
  note?: string | null;
}) {
  const angle = labelOf(options.angles, script.angle);
  const hint = options.angles.find((a) => a.id === script.angle)?.hint ?? "";
  const editing = actions.editingId === script.id;
  return (
    <article className={`version-card saved${compact ? " compact" : ""}`} data-angle={script.angle}>
      {!compact && (
        <header className="version-head">
          <b>{angle}</b>
          <span className="muted">{hint}</span>
          {script.favorite && (
            <Tag className="tag imp done" style={{ marginInlineStart: "auto" }}>
              已收藏
            </Tag>
          )}
        </header>
      )}
      {editing ? (
        <Input.TextArea
          aria-label={`改${angle}`}
          value={actions.editText}
          autoSize={{ minRows: 2, maxRows: 6 }}
          onChange={(e) => actions.onEditChange(e.target.value)}
        />
      ) : (
        <div className="version-text" title={script.content}>
          {script.content}
        </div>
      )}
      {script.original && script.original !== script.content && !editing && (
        <details className="version-original">
          <summary>模型最初写的</summary>
          <div>{script.original}</div>
        </details>
      )}
      {note && <div className="version-note">重写过一版：{note}</div>}
      {script.warnings.length > 0 && (
        <ul className="version-warnings">
          {script.warnings.map((w) => (
            <li key={w}>提醒：{w}</li>
          ))}
        </ul>
      )}
      <div className="version-actions">
        <Button size="small" type="link" aria-label={`复制${angle}`} onClick={() => actions.onCopy(script)}>
          复制
        </Button>
        {editing ? (
          <Button size="small" type="link" disabled={!actions.editText.trim()} onClick={() => actions.onEdit(script, actions.editText)}>
            改好了
          </Button>
        ) : (
          <Button size="small" type="link" aria-label={`改一改${angle}`} onClick={() => actions.onEdit(script, null)}>
            改一改
          </Button>
        )}
        <Button
          size="small" type="link" className={script.favorite ? "starred" : undefined}
          aria-label={`${script.favorite ? "取消收藏" : "收藏"}${angle}`} onClick={() => actions.onFavorite(script)}
        >
          {script.favorite ? "★ 已收藏" : "☆ 收藏"}
        </Button>
        {!compact && (
          <Button size="small" type="link" aria-label={`重写${angle}`} onClick={() => actions.onRegenerate(script)}>
            重写这一版
          </Button>
        )}
        <Popconfirm title="删掉这条话术？" description="删了就没了" onConfirm={() => actions.onDelete(script)}>
          <Button size="small" type="link" danger aria-label={`删除${angle}`}>
            删除
          </Button>
        </Popconfirm>
        <Segmented
          size="small" className="outcome" aria-label={`${angle}的效果`}
          value={script.outcome}
          options={options.outcomes.map((o) => ({ value: o, label: OUTCOME_LABELS[o] ?? o }))}
          onChange={(v) => actions.onOutcome(script, String(v))}
        />
      </div>
    </article>
  );
}

/** 历史记录里的一次生成 */
export function HistoryGroup({
  scripts, options, actions,
}: {
  scripts: Script[];
  options: ScriptOptions;
  actions: VersionActions;
}) {
  const first = scripts[0];
  return (
    <div className="history-group">
      <div className="history-head">
        <button type="button" className="row-open" title="给这个人写话术" onClick={() => actions.onPickCustomer(first.customerId)}>
          {first.customerName}
        </button>
        <Tag className="tag none">{labelOf(options.scenes, first.scene)}</Tag>
        <span className="muted">{labelOf(options.tones, first.tone)}</span>
        <span className="muted">{dayjs(first.createdAt).format("MM-DD HH:mm")}</span>
        {scripts.length > 1 && <span className="muted">{scripts.length} 版</span>}
      </div>
      <div className="history-rows">
        {scripts.map((s) => (
          <VersionCard key={s.id} script={s} options={options} compact actions={actions} />
        ))}
      </div>
    </div>
  );
}
