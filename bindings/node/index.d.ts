export type Trust = 'user' | 'document' | 'tool' | 'web' | 'agent'
export type When = string | number
export type Reply = Record<string, any>

export interface StoreArguments {
  name?: string
  text?: string
  subject?: string
  attribute?: string
  value?: string
  valid_from?: When
  cardinality?: 'one' | 'many'
  definition?: string
  new_attribute?: boolean
  source?: string
  trust?: Trust
}

export class Memory {
  constructor(path: string, options?: { model?: string })
  define(attribute: string, description?: string, options?: { many?: boolean }): void
  /** readFrom: a file that states this value, or { file, pattern }. The fact then follows the file. */
  set(subject: string, attribute: string, value: string | number, options?: { since?: When; source?: string; trust?: Trust; readFrom?: string | { file: string; pattern?: string } }): Reply
  probes(): { subject: string; attribute: string; file: string; pattern: string; could_not_check: string | null }[]
  add(subject: string, attribute: string, value: string | number, options?: { since?: When; source?: string; trust?: Trust }): Reply
  remove(subject: string, attribute: string, value: string | number, options?: { since?: When }): boolean
  get(subject: string, attribute: string, options?: { at?: When }): string | string[] | null
  history(subject: string, attribute: string): { value: string; since: When; until: When | null; source: string; trust: Trust }[]
  teach(wording: string, attribute: string, options?: { source?: string }): string
  unteach(wording: string): boolean
  /** Questions the store can answer. about: a subject, or the words typed so far. An answer from ask also has suggest(). */
  /** What is stored that bears on a request ("Help me find recipes for Maya"), as text for a language model's prompt. */
  context(request: string, options?: { maxChars?: number; now?: When }): string
  suggest(about?: string, options?: { limit?: number; after?: unknown }): string[]
  wordings(): Record<string, string>
  ask(question: string, options?: { now?: When; means?: string; after?: unknown }): { ask(question: string, options?: { now?: When }): any; suggest(limit?: number): string[]; also_ask: string[]; answer: string; status: string; yes: boolean | null; values: string[]; subject: string | null; attribute: string | null; via: string; facts: Reply[]; held: Reply[]; passages: string[] }
  why(subject: string, attribute: string): string
  save(name: string, text: string, options?: { files?: string[]; source?: string; trust?: Trust }): number
  saveFile(path: string, options?: { name?: string; source?: string; trust?: Trust }): number
  stale(): Record<string, string[]>
  confirm(name: string): number
  find(query: string, options?: { limit?: number }): string[]
  store(args: StoreArguments): Reply
  search(query: string, options?: { limit?: number; mode?: 'auto' | 'keyword' | 'semantic' | 'hybrid'; max_tokens?: number }): Reply
  grep(text: string, options?: { limit?: number }): Reply
  read(name: string, options?: { version?: number; max_tokens?: number }): Reply
  fact(subject?: string, attribute?: string): Reply
  timeline(subject: string, attribute: string, options?: { at?: When; as_of_write?: number }): Reply
  resolve(args?: { held_id?: number; accept?: boolean }): Reply
  undo(args?: { write?: number }): Reply
  forget(args: { name?: string; subject?: string }): Reply
}
