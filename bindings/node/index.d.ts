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
