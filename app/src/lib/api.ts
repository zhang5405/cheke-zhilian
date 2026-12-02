import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { writeText as writeClipboard } from "@tauri-apps/plugin-clipboard-manager";
import type {
  Added, ChatPreview, CustomerDetail, CustomerMatches, EmbedProgress, EmbedStatus, EmbedSummary, EngineError,
  EngineProgress, EngineStatus, ExtractProgress, ExtractSummary, ImportPlan, ImportProgress, ImportResult, ImportSummary,
  ImportedCustomer, LibraryRow, ModelList, Provider, ProviderInput, Routing, ScanResult, SheetPreview, Template,
  Script, ScriptOptions, ScriptProgress, ScriptRequest, TestReport, UsageRow, Vehicle, VehicleField, VehicleInput,
  VehicleMatches, ActionList, AsrProgress, AsrSummary, ExtractEstimate, Generation, LocalModelStatus, ModelProgress,
  MonthStat, Overview, PendingVoice,
} from "./types";

/** 在桌面程序里运行才有 Tauri 的桥；用浏览器打开页面调试时没有。 */
export const inDesktop = () => "__TAURI_INTERNALS__" in window;

export const scanWechat = () => invoke<ScanResult>("scan_wechat");

export const engineStatus = () => invoke<EngineStatus>("engine_status");

/** 预览一个联系人最近的聊天记录。明文文件 Rust 那边读完就删了。 */
export const previewContact = (contactId: string) => invoke<ChatPreview>("preview_contact", { contactId });

/* ---------- 客户库与标签 */

export const libraryCustomers = () => invoke<LibraryRow[]>("library_customers");

export const customerDetail = (id: number) => invoke<CustomerDetail>("customer_detail", { id });

/** 给选中的客户分析标签。全部做完才返回汇总，进度靠 `onExtractProgress`。 */
export const startExtract = (ids: number[]) => invoke<ExtractSummary>("start_extract", { ids });

export const cancelExtract = () => invoke<void>("cancel_extract");

export function onExtractProgress(fn: (p: ExtractProgress) => void): Promise<UnlistenFn> {
  return listen<ExtractProgress>("extract-progress", (e) => fn(e.payload));
}

/* ---------- 设置 */

export const listProviders = () => invoke<Provider[]>("list_providers");

export const saveProvider = (input: ProviderInput) => invoke<number>("save_provider", { input });

export const deleteProvider = (id: number) => invoke<void>("delete_provider", { id });

/** 这套配置下有哪些模型能用。表单还没保存也能查。 */
export const listModels = (input: ProviderInput) => invoke<ModelList>("list_models", { input });

/** 试一下这类任务配的模型通不通。`provider` 是表单里正在填的内容。 */
export const testRouting = (routing: Routing, provider?: ProviderInput) =>
  invoke<TestReport>("test_routing", { routing, provider });

export const getRouting = () => invoke<Routing[]>("get_routing");

export const setRouting = (routing: Routing) => invoke<void>("set_routing", { routing });

export const getUsage = () => invoke<UsageRow[]>("get_usage");

/** 已经导入过的客户。数据库打不开时这个调用会失败，原因在错误里。 */
export const importedCustomers = () => invoke<ImportedCustomer[]>("imported_customers");

/** 导入选中的客户。全部做完才返回汇总，进度靠 `onImportProgress`。 */
export const importSelected = (ids: string[], scanId?: string | null) =>
  invoke<ImportSummary>("import_selected", { ids, scanId });

/** 引擎每报一次进度就调一次 `fn`；返回的 Promise 解决后拿到取消订阅的函数。 */
export function onEngineProgress(fn: (p: EngineProgress) => void): Promise<UnlistenFn> {
  return listen<EngineProgress>("engine-progress", (e) => fn(e.payload));
}

export function onImportProgress(fn: (p: ImportProgress) => void): Promise<UnlistenFn> {
  return listen<ImportProgress>("import-progress", (e) => fn(e.payload));
}

/* ---------- 车源 */

/** 车源清单。给了 `status` 就只列那一种。 */
export const listVehicles = (status?: "active" | "sold") => invoke<Vehicle[]>("list_vehicles", { status: status ?? null });

export const vehicleFields = () => invoke<VehicleField[]>("vehicle_fields");

export const saveVehicle = (id: number | null, input: VehicleInput) => invoke<Vehicle>("save_vehicle", { id, input });

/** 把模型认出来的几台车加进车源。和库里重复的不放。 */
export const addVehicles = (inputs: VehicleInput[]) => invoke<Added>("add_vehicles", { inputs });

export const deleteVehicle = (id: number) => invoke<void>("delete_vehicle", { id });

export const setVehicleStatus = (id: number, status: "active" | "sold") =>
  invoke<Vehicle>("set_vehicle_status", { id, status });

/** 弹出选文件的窗口，回来的是选中的表格路径。没选是 null。 */
export const pickSpreadsheet = () =>
  openDialog({ multiple: false, directory: false, filters: [{ name: "表格", extensions: ["xlsx", "xls", "csv"] }] });

export const readVehicleSheet = (path: string, sheet: string | null, headerRow: number) =>
  invoke<SheetPreview>("read_vehicle_sheet", { path, sheet, headerRow });

/** 导入之前按指的记法试读前 20 行，看看认得对不对。不存。 */
export const previewVehicleRows = (plan: ImportPlan) => invoke<VehicleInput[]>("preview_vehicle_rows", { plan });

export const importVehicles = (plan: ImportPlan) => invoke<ImportResult>("import_vehicles", { plan });

/** 一句话认成一台车的各项。只认不存，不用联网。 */
export const recognizeVehicle = (text: string) => invoke<VehicleInput>("recognize_vehicle", { text });

/** 一段文字（车商发来的车单）让模型认成几台车。文字会发给模型。 */
export const parseVehicleText = (text: string) => invoke<VehicleInput[]>("parse_vehicle_text", { text });

export const vehicleTemplates = () => invoke<Template[]>("vehicle_templates");

export const deleteVehicleTemplate = (id: number) => invoke<void>("delete_vehicle_template", { id });

/* ---------- 向量与匹配 */

export const embeddingStatus = () => invoke<EmbedStatus>("embedding_status");

/** 把缺的、过时的向量补上。全部做完才返回汇总，进度靠 `onEmbedProgress`。 */
export const rebuildEmbeddings = () => invoke<EmbedSummary>("rebuild_embeddings");

/** 车源有增有改时后台也会补向量，所以这个事件不一定是自己点的「更新向量」发出来的。 */
export function onEmbedProgress(fn: (p: EmbedProgress) => void): Promise<UnlistenFn> {
  return listen<EmbedProgress>("embed-progress", (e) => fn(e.payload));
}

/** 人找车：给一个客户排在售的车。 */
export const matchCustomer = (id: number) => invoke<VehicleMatches>("match_customer", { id });

/** 车找人：给一台车排分析过的客户。 */
export const matchVehicle = (id: number) => invoke<CustomerMatches>("match_vehicle", { id });

/* ---------- 语音转写 */

/** 等着转写的语音。给了客户 id 只看这个客户的。 */
export const pendingVoice = (customerId?: number | null) =>
  invoke<PendingVoice[]>("pending_voice", { customerId: customerId ?? null });

/** 转写语音。`ids` 是消息的 id，不给就是全部等着转写的。全部做完才返回汇总，进度靠 `onAsrProgress`。 */
export const startTranscribe = (ids?: number[] | null) => invoke<AsrSummary>("start_transcribe", { ids: ids ?? null });

export const cancelTranscribe = () => invoke<void>("cancel_transcribe");

/** 导入完后台也会自动转，所以这个事件不一定是自己点的那次发出来的。 */
export function onAsrProgress(fn: (p: AsrProgress) => void): Promise<UnlistenFn> {
  return listen<AsrProgress>("asr-progress", (e) => fn(e.payload));
}

/** 本机转写的模型下没下载、下到哪了。 */
export const localAsrStatus = () => invoke<LocalModelStatus>("local_asr_status");

/** 下载本机转写的模型（239 MB）。断了下次接着下。进度靠 `onModelProgress`。 */
export const localAsrDownload = () => invoke<LocalModelStatus>("local_asr_download");

export const cancelLocalAsrDownload = () => invoke<void>("local_asr_cancel_download");

export function onModelProgress(fn: (p: ModelProgress) => void): Promise<UnlistenFn> {
  return listen<ModelProgress>("asr-model-progress", (e) => fn(e.payload));
}

/** 试一下本机转写能不能跑：加载模型，回用了多久。 */
export const localAsrTest = () => invoke<string>("local_asr_test");

/** 开始分析之前估一估：每个客户大概多久。没记录时是 null。 */
export const extractEstimate = () => invoke<ExtractEstimate | null>("extract_estimate");

/* ---------- 工作台 */

export const workbenchOverview = () => invoke<Overview>("workbench_overview");

/** 今日行动清单。默认一天的 20 人；要全部就传个大数。 */
export const workbenchActions = (limit = 20) => invoke<ActionList>("workbench_actions", { limit });

export const workbenchMonthly = (months = 6) => invoke<MonthStat[]>("workbench_monthly", { months });

/* ---------- 话术 */

/** 六个场景、三种语气、三个角度。界面照这个排 */
export const scriptOptions = () => invoke<ScriptOptions>("script_options");

/** 给一个客户写一组话术。全部写完才返回，字是边生成边送出来的，靠 `onScriptProgress`。 */
export const generateScripts = (request: ScriptRequest) => invoke<Generation>("generate_scripts", { request });

export function onScriptProgress(fn: (p: ScriptProgress) => void): Promise<UnlistenFn> {
  return listen<ScriptProgress>("script-progress", (e) => fn(e.payload));
}

/** 话术记录，新的在前。 */
export const listScripts = (customerId?: number | null, favorites = false) =>
  invoke<Script[]>("list_scripts", { customerId: customerId ?? null, favorites });

/** 改字、收藏、标效果。没传的那项不动。 */
export const updateScript = (id: number, change: { content?: string; favorite?: boolean; outcome?: string }) =>
  invoke<Script>("update_script", { id, content: change.content ?? null, favorite: change.favorite ?? null, outcome: change.outcome ?? null });

export const deleteScript = (id: number) => invoke<void>("delete_script", { id });

/** 复制到剪贴板。桌面程序里走系统剪贴板；浏览器预览里用网页自己的。 */
export async function copyText(text: string): Promise<void> {
  if (inDesktop()) {
    await writeClipboard(text);
    return;
  }
  await navigator.clipboard.writeText(text);
}

/** Rust 那边拒绝时给的是 { code, message }；别的情况统一包成一个错误。 */
export function toEngineError(e: unknown): EngineError {
  if (typeof e === "object" && e !== null && "code" in e && "message" in e) {
    return e as EngineError;
  }
  return { code: "UNKNOWN", message: String(e) };
}
