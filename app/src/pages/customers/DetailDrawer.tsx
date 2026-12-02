import { useEffect, useState } from "react";
import { Alert, Button, Drawer, Empty, Spin, Tag } from "antd";
import dayjs from "dayjs";
import ChatTimeline from "../../components/ChatTimeline";
import { copyText, customerDetail, inDesktop, listScripts, onAsrProgress, pendingVoice, startTranscribe, toEngineError } from "../../lib/api";
import { demoDetail } from "../../lib/demo";
import { fmtInt } from "../../lib/format";
import { budgetText, INTENTS, LAYERS, SCENE_LABELS, tagLabel } from "../../lib/labels";
import type { CustomerDetail, EngineError, Script } from "../../lib/types";

/**
 * 一个客户的详情：画像、五层标签（每条带原话证据）、全部聊天记录。
 * 点一条标签的证据，下面的聊天记录会滚到那句原话并高亮。
 */
export default function DetailDrawer({
  id,
  analyzing,
  onClose,
  onAnalyze,
  onMatch,
  onScript,
}: {
  id: number | null;
  /** 正在批量分析时，不让再点「分析」 */
  analyzing: boolean;
  onClose: () => void;
  onAnalyze: (id: number) => void;
  /** 去匹配中心给这个客户找车 */
  onMatch: (id: number) => void;
  /** 去话术页给这个客户写一条 */
  onScript: (id: number) => void;
}) {
  const demo = !inDesktop();
  const [detail, setDetail] = useState<CustomerDetail | null>(null);
  const [failure, setFailure] = useState<EngineError | null>(null);
  const [highlight, setHighlight] = useState<number | null>(null);
  // 这个客户写过的话术，新的在前
  const [scripts, setScripts] = useState<Script[]>([]);
  // 转写语音：进行中、出错
  const [transcribing, setTranscribing] = useState(false);
  const [transcribeError, setTranscribeError] = useState<string | null>(null);
  // 每个客户最近一次转写完的时刻。比分析标签的时间晚，就该提醒重新分析
  const [transcribedAt, setTranscribedAt] = useState<Record<number, number>>({});
  // 重新读详情用的记号
  const [reload, setReload] = useState(0);

  useEffect(() => {
    setTranscribeError(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id]);

  useEffect(() => {
    setHighlight(null);
    if (id === null) {
      setDetail(null);
      return;
    }
    let alive = true;
    setFailure(null);
    setDetail(null);
    const load = demo ? Promise.resolve(demoDetail()) : customerDetail(id);
    load.then((d) => alive && setDetail(d)).catch((e) => alive && setFailure(toEngineError(e)));
    return () => {
      alive = false;
    };
    // demoDetail 每次给同一份，不用进依赖
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id, demo, reload]);

  // 不管在哪转的（客户库里、这个抽屉里、导入完自动转），转完了记下是哪几个客户、什么时候；
  // 正开着的那个人就重新读一遍，语音下面才有字
  const customerId = id;
  useEffect(() => {
    if (!inDesktop()) return;
    let alive = true;
    let stop: (() => void) | undefined;
    onAsrProgress((p) => {
      if (!alive || p.phase !== "finished" || !p.customers?.length) return;
      const now = Date.now();
      setTranscribedAt((prev) => {
        const next = { ...prev };
        for (const c of p.customers ?? []) next[c] = now;
        return next;
      });
      if (p.customers?.includes(customerId ?? -1)) setReload((n) => n + 1);
    })
      .then((fn) => (alive ? (stop = fn) : fn()))
      .catch(() => {});
    return () => {
      alive = false;
      stop?.();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [customerId]);

  useEffect(() => {
    if (id === null || !inDesktop()) {
      setScripts([]);
      return;
    }
    let alive = true;
    listScripts(id)
      .then((rows) => alive && setScripts(rows.slice(0, 9)))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [id]);

  const row = detail?.row;
  const analyzed = !!row?.profileExtractedAt;
  const intent = row?.intentLevel ? INTENTS[row.intentLevel] : null;
  // 还没转写的语音
  const voicePending = detail?.messages.filter((m) => m.voice && !m.voice.transcript).length ?? 0;

  /** 转写这个客户的语音。转完重新读，要是分析过就提醒重新分析 */
  async function transcribe() {
    if (customerId === null) return;
    setTranscribeError(null);
    setTranscribing(true);
    try {
      const list = await pendingVoice(customerId);
      if (list.length === 0) {
        setTranscribeError("这个客户没有等着转写的语音。");
        return;
      }
      await startTranscribe(list.map((p) => p.messageId));
    } catch (e) {
      setTranscribeError(toEngineError(e).message);
    } finally {
      setTranscribing(false);
      setReload((n) => n + 1);
    }
  }

  return (
    <Drawer
      open={id !== null}
      onClose={onClose}
      width={780}
      className="detail-drawer"
      title={
        row && (
          <span className="pv-title">
            {row.name}
            {row.nickname && row.nickname !== row.name && <span className="pv-sub">{row.nickname}</span>}
          </span>
        )
      }
      extra={
        row &&
        (row.intentLevel ? (
          <Tag className={`tag intent ${row.intentLevel}`} title={intent?.hint}>
            {row.intentLevel} {intent?.label}
          </Tag>
        ) : (
          <Tag className="tag imp none">还没分析</Tag>
        ))
      }
    >
      {!detail && !failure && (
        <div className="pv-loading">
          <Spin size="small" />
          <span>正在读取…</span>
        </div>
      )}
      {failure && <Alert type="error" showIcon message="读不出这个客户" description={<div className="err">{failure.message}</div>} />}
      {detail && row && (
        <div className="detail">
          <div className="pv-meta">
            <span>{row.isGroup ? "群聊" : "单聊"}</span>
            <span>聊天记录 {fmtInt(row.msgCount)} 条</span>
            {row.inactiveDays !== null && <span>断联 {fmtInt(row.inactiveDays)} 天</span>}
            {(row.budgetMin !== null || row.budgetMax !== null) && <span>预算 {budgetText(row.budgetMin, row.budgetMax)}</span>}
            {row.profileExtractedAt && (
              <span>
                分析于 {dayjs(row.profileExtractedAt).format("MM-DD HH:mm")}
                {detail.model && ` · ${detail.model}`}
              </span>
            )}
          </div>

          {!analyzed && (
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description="这个客户还没有分析过，暂时没有画像和标签"
              className="detail-empty"
            >
              <Button type="primary" disabled={analyzing} onClick={() => onAnalyze(row.id)}>
                分析这个客户
              </Button>
            </Empty>
          )}

          {analyzed && (
            <>
              {transcribedAt[row.id] && transcribedAt[row.id] > Date.parse(row.profileExtractedAt ?? "") && (
                <Alert
                  type="info" showIcon className="detail-stale"
                  message="语音转好了。分析标签的时候模型没听到这些话，重新分析一次会更准"
                  action={
                    <Button size="small" type="primary" disabled={analyzing} onClick={() => onAnalyze(row.id)}>
                      重新分析
                    </Button>
                  }
                />
              )}
              {row.stale && (
                <Alert
                  type="warning" showIcon className="detail-stale"
                  message="分析之后又导入了新消息，画像可能过时了"
                  action={
                    <Button size="small" disabled={analyzing} onClick={() => onAnalyze(row.id)}>
                      重新分析
                    </Button>
                  }
                />
              )}
              <section className="profile-card">
                <div className="block-head">
                  <h4>画像</h4>
                  <Button size="small" onClick={() => onMatch(row.id)}>
                    给他找车
                  </Button>
                </div>
                {row.profileSummary ? (
                  <p>{row.profileSummary}</p>
                ) : (
                  <p className="muted">模型这次没有写出画像摘要。</p>
                )}
                {detail.note && <p className="muted">{detail.note}</p>}
              </section>

              <section className="tags-block">
                <div className="block-head">
                  <h4>标签</h4>
                  <span className="muted">每条都附了原话，点一下能跳到聊天记录</span>
                  <Button size="small" disabled={analyzing} onClick={() => onAnalyze(row.id)}>
                    重新分析
                  </Button>
                </div>
                {detail.tags.length === 0 && <p className="muted">没有抽出标签。可能是聊得太少，模型不敢下结论。</p>}
                {LAYERS.map((layer) => {
                  const group = detail.tags.filter((t) => t.category === layer);
                  if (group.length === 0) return null;
                  return (
                    <div className="tag-layer" key={layer}>
                      <div className="tag-layer-name">{layer}</div>
                      {group.map((tag) => (
                        <div className="tag-item" key={tag.id}>
                          <div className="tag-line">
                            <span className="tag-label">{tagLabel(tag.key)}</span>
                            <span className={`tag-value${tag.key === "intent_level" ? ` intent ${tag.value}` : ""}`}>
                              {tag.key === "intent_level" && INTENTS[tag.value]
                                ? `${tag.value} ${INTENTS[tag.value].label}`
                                : tag.value}
                            </span>
                            {tag.source === "rule" ? (
                              <span className="tag-src">程序计算</span>
                            ) : tag.confidence !== null ? (
                              <span className="tag-src" title="模型对这条标签的把握">
                                把握 {Math.round(tag.confidence * 100)}%
                              </span>
                            ) : null}
                          </div>
                          <div className="tag-evidence">
                            {tag.evidenceMessageId !== null ? (
                              <button
                                type="button"
                                className="evidence"
                                title="点一下跳到聊天原文"
                                onClick={() => setHighlight(tag.evidenceMessageId)}
                              >
                                <span className="quote">{tag.evidenceText ? `“${tag.evidenceText}”` : "看聊天原文"}</span>
                                {tag.evidenceTime && (
                                  <span className="mono when">{dayjs(tag.evidenceTime).format("MM-DD HH:mm")}</span>
                                )}
                              </button>
                            ) : tag.source === "rule" ? null : (
                              <span className="tag-src">没有找到对应的原话</span>
                            )}
                          </div>
                        </div>
                      ))}
                    </div>
                  );
                })}
              </section>

              <section className="tags-block">
                <div className="block-head">
                  <h4>历史话术</h4>
                  <span className="muted">{scripts.length ? `最近 ${fmtInt(scripts.length)} 条，在「话术」页能改` : "还没给这个人写过"}</span>
                  <Button size="small" type="primary" onClick={() => onScript(row.id)}>
                    写一条话术
                  </Button>
                </div>
                {scripts.map((s) => (
                  <div className="tag-item script-item" key={s.id}>
                    <div className="tag-line">
                      <span className="tag-label">{SCENE_LABELS[s.scene] ?? s.scene}</span>
                      <span className="tag-src">{dayjs(s.createdAt).format("MM-DD HH:mm")}</span>
                      <Button
                        size="small" type="text"
                        onClick={() => copyText(s.content).catch(() => undefined)}
                      >
                        复制
                      </Button>
                    </div>
                    <div className="script-clip">{s.content}</div>
                  </div>
                ))}
              </section>
            </>
          )}

          <section className="chat-block">
            <div className="block-head">
              <h4>聊天记录</h4>
              <span className="muted">{fmtInt(detail.messages.length)} 条，旧的在上</span>
              {transcribeError && (
                <Alert type="error" showIcon closable message={transcribeError} onClose={() => setTranscribeError(null)} style={{ margin: 0 }} />
              )}
              {(voicePending > 0 || transcribing) && (
                <Button size="small" type="primary" loading={transcribing} onClick={transcribe}>
                  {transcribing ? "正在转写语音" : `转写语音（${fmtInt(voicePending)} 条）`}
                </Button>
              )}
              {highlight !== null && (
                <Button size="small" type="text" onClick={() => setHighlight(null)}>
                  取消高亮
                </Button>
              )}
            </div>
            {detail.messages.length === 0 ? (
              <p className="muted">库里没有这个客户的聊天记录。</p>
            ) : (
              <ChatTimeline lines={detail.messages} group={row.isGroup} highlightId={highlight} />
            )}
          </section>
        </div>
      )}
    </Drawer>
  );
}
