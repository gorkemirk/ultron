import { call, on, type Unlisten } from './core';

export type ProviderId =
  | 'gemini'
  | 'openai'
  | 'anthropic'
  | 'chatgpt_plan'
  | 'antigravity'
  | 'claude_code';

export type VoiceBackendId = 'gemini_live' | 'openai_live' | 'cascaded';

export interface Citation {
  title: string;
  url: string;
}

export interface ToolTrace {
  id: string;
  name: string;
  summary: string;
  status: 'running' | 'waiting_confirm' | 'done' | 'denied' | 'failed';
  output_preview: string | null;
}

export interface MetricTile {
  label: string;
  value: string;
  unit?: string | null;
}

export type ResultCard =
  | {
      kind: 'metrics';
      title: string;
      subtitle?: string | null;
      items: MetricTile[];
    }
  | {
      kind: 'article';
      title: string;
      url: string;
      source: string;
      snippet?: string | null;
      published?: string | null;
    };

export interface ChatMessage {
  id: string;
  role: 'user' | 'assistant' | 'system' | 'tool';
  text: string;
  citations: Citation[];
  tools: ToolTrace[];
  cards?: ResultCard[];
  provider: ProviderId | null;
  model: string | null;
  created_ms: number;
}

export interface ConversationSummary {
  id: string;
  title: string;
  updated_ms: number;
  message_count: number;
}

export interface Conversation {
  id: string;
  title: string;
  created_ms: number;
  updated_ms: number;
  last_interaction_id: string | null;
  messages: ChatMessage[];
}

export interface HistoryPayload {
  current: Conversation;
  recent: ConversationSummary[];
}

export interface AccountStatus {
  provider: ProviderId;
  connected: boolean;
  label: string | null;
  free_tier: boolean;
  warning: string | null;
}

export interface UsageSummary {
  today_usd: number;
  month_usd: number;
  daily_limit_usd: number;
  today_requests: number;
  today_input_tokens: number;
  today_output_tokens: number;
}

export interface StreamStartPayload {
  conversation_id: string;
  message_id: string;
  provider: ProviderId;
  model: string;
}

export interface StreamDeltaPayload {
  message_id: string;
  delta: string;
}

export interface StreamCitationsPayload {
  message_id: string;
  citations: Citation[];
}

export interface StreamDonePayload {
  message_id: string;
  message: ChatMessage;
}

export interface StreamErrorPayload {
  message_id: string;
  message: string;
}

export interface SearchHit {
  conversation_id: string;
  conversation_title: string;
  message_id: string;
  snippet: string;
  created_ms: number;
  score: number;
}

export function listAccounts(): Promise<AccountStatus[]> {
  return call<AccountStatus[]>('accounts_list');
}

export function setApiKey(
  provider: ProviderId,
  apiKey: string,
): Promise<AccountStatus> {
  return call<AccountStatus>('account_set_api_key', {
    provider,
    apiKey,
  });
}

export function removeAccount(provider: ProviderId): Promise<void> {
  return call<void>('account_remove', { provider });
}

export function getUsageSummary(): Promise<UsageSummary> {
  return call<UsageSummary>('usage_summary');
}

export function getConversationHistory(): Promise<HistoryPayload> {
  return call<HistoryPayload>('conversation_history');
}

export function startNewConversation(): Promise<Conversation> {
  return call<Conversation>('conversation_new');
}

/** Goes on with an earlier conversation. */
export function openConversation(id: string): Promise<Conversation> {
  return call<Conversation>('conversation_open', { id });
}

export function stopConversation(): Promise<void> {
  return call<void>('conversation_stop');
}

export function searchConversations(query: string): Promise<SearchHit[]> {
  return call<SearchHit[]>('conversation_search', { query });
}

export interface ConfirmationRequest {
  id: string;
  tool_name: string;
  tier: 't0' | 't1' | 't2' | 't3';
  summary: string;
  details: string;
  tainted: boolean;
}

export interface ToolTracePayload {
  message_id: string;
  trace: ToolTrace;
}

export interface SpeechWorkerStatus {
  enabled: boolean;
  running: boolean;
  listening: boolean;
  model_found: boolean;
  model_dir: string | null;
  last_error: string | null;
}

/** The core checks by itself that a real click or key press made this call. */
export function respondConfirmation(id: string, approved: boolean): Promise<void> {
  return call<void>('confirmation_respond', { id, approved });
}

export function triggerEmergencyStop(): Promise<void> {
  return call<void>('agent_emergency_stop');
}

export function readMemory(): Promise<string> {
  return call<string>('memory_read');
}

export function writeMemory(content: string): Promise<void> {
  return call<void>('memory_write', { content });
}

export function getSpeechStatus(): Promise<SpeechWorkerStatus> {
  return call<SpeechWorkerStatus>('speech_status');
}

export function loginChatGptPlan(): Promise<AccountStatus> {
  return call<AccountStatus>('account_login_chatgpt');
}

export function loginAntigravity(): Promise<{
  installed: boolean;
  path: string | null;
  signed_in: boolean;
}> {
  return call('account_login_antigravity');
}

export function onStreamStart(handler: (payload: StreamStartPayload) => void): Promise<Unlisten> {
  return on<StreamStartPayload>('conversation:start', handler);
}

export function onStreamDelta(handler: (payload: StreamDeltaPayload) => void): Promise<Unlisten> {
  return on<StreamDeltaPayload>('conversation:delta', handler);
}

export function onStreamCitations(
  handler: (payload: StreamCitationsPayload) => void,
): Promise<Unlisten> {
  return on<StreamCitationsPayload>('conversation:citations', handler);
}

export function onStreamTool(handler: (payload: ToolTracePayload) => void): Promise<Unlisten> {
  return on<ToolTracePayload>('conversation:tool', handler);
}

export function onStreamDone(handler: (payload: StreamDonePayload) => void): Promise<Unlisten> {
  return on<StreamDonePayload>('conversation:done', handler);
}

export function onStreamError(handler: (payload: StreamErrorPayload) => void): Promise<Unlisten> {
  return on<StreamErrorPayload>('conversation:error', handler);
}

export function onConfirmationRequest(
  handler: (req: ConfirmationRequest) => void,
): Promise<Unlisten> {
  return on<ConfirmationRequest>('confirmation:request', handler);
}

export function onConfirmationClear(handler: (id: string) => void): Promise<Unlisten> {
  return on<string>('confirmation:clear', handler);
}
