'use strict'

// KeptDB for Node.js. The native module is built by `npm run build`.
const { Native } = require('./keptdb.node')

/**
 * One memory file.
 *
 * Every method takes an object of named arguments and returns an object.
 * Lookups carry a `status`: 'found', 'not_recorded', 'conflicting', or for
 * search 'weak_match'. A request the store refuses throws an Error whose
 * message says what to do. Calls are synchronous.
 */
class Memory {
  /**
   * @param {string} path  the database file; created if it does not exist
   * @param {{model?: string}} [options]  `model` is a Model2Vec embedding
   *   model for search by meaning: a Hugging Face repository name such as
   *   'minishlab/potion-base-8M', or a local folder. Downloaded on first use.
   */
  constructor(path, options = {}) {
    this.native = new Native(String(path), options.model ?? null)
    this.kinds = {}
  }

  call(tool, args = {}) {
    const given = Object.fromEntries(Object.entries(args).filter(([, v]) => v !== undefined && v !== null))
    return JSON.parse(this.native.call(tool, JSON.stringify(given)))
  }

  // ---- the short way ----

  many(attribute) {
    if (!(attribute in this.kinds)) {
      this.kinds = Object.fromEntries(this.call('fact').catalogue.map(a => [a.attribute, a.cardinality === 'many']))
    }
    return this.kinds[attribute]
  }

  ensure(attribute, many) {
    const known = this.many(attribute)
    if (known === undefined) this.define(attribute, '', { many })
    else if (known !== many) {
      throw new Error(known
        ? `'${attribute}' holds several values at once: use add() and remove()`
        : `'${attribute}' holds one value at a time: use set()`)
    }
  }

  /**
   * Describe an attribute before using it. Optional: set() and add() define
   * an attribute the first time they see it. `many: false` means one value at
   * a time (a city, a plan); `many: true` means values add up (allergies).
   */
  define(attribute, description = '', { many = false } = {}) {
    this.call('define', { attribute, many, definition: description })
    this.kinds[attribute] = many
  }

  /** Record the value of something that has one value at a time. Options: since, source, trust. */
  set(subject, attribute, value, { since, source, trust = 'user', readFrom } = {}) {
    this.ensure(attribute, false)
    // readFrom: a file that states this value, or { file, pattern }. The fact is
    // then read from the file again before every answer, so it follows the file.
    return this.call('store', { subject, attribute, value: String(value), valid_from: since, source, trust, read_from: readFrom }).fact
  }

  /** Facts that are read from files, and any that could not be checked. */
  probes() {
    return this.call('probes', {})
  }

  /** Add a value to something that holds several. Options: since, source, trust. */
  add(subject, attribute, value, { since, source, trust = 'user' } = {}) {
    this.ensure(attribute, true)
    return this.call('store', { subject, attribute, value: String(value), valid_from: since, source, trust }).fact
  }

  /** Say a value stopped being true. It stays in the history. */
  remove(subject, attribute, value, { since } = {}) {
    return this.call('retract', { subject, attribute, value: String(value), at: since }).ended > 0
  }

  /** What is true now, or on a date ({at}). A value or null; an array for attributes that hold several. */
  get(subject, attribute, { at } = {}) {
    const many = this.many(attribute)
    if (many === undefined) return null
    const reply = at === undefined ? this.call('fact', { subject, attribute }) : this.call('timeline', { subject, attribute, at })
    const values = reply.values ?? []
    return many ? values : (values[0] ?? null)
  }

  /** Every value recorded, oldest first: {value, since, until, source, trust}. */
  history(subject, attribute) {
    if (this.many(attribute) === undefined) return []
    return (this.call('timeline', { subject, attribute }).history ?? []).filter(f => !f.held)
      .map(f => ({ value: f.value, since: f.valid_from, until: f.valid_to, source: f.source, trust: f.trust }))
  }

  /**
   * Answer a question in plain words from what is stored. Returns
   * { answer, status, yes, values, subject, attribute, via, facts, held, passages }.
   * No language model is used; when it cannot tell what is asked it says so.
   */
  ask(question, { now, means, after } = {}) {
    const before = after && after.about && after.about.subject ? after.about : undefined
    const reply = this.call('ask', { question, now, means, after: before })
    // What a follow-up is about: this answer's subject and attribute, or the ones before.
    const about = { subject: reply.subject ?? before?.subject ?? null, attribute: reply.attribute ?? before?.attribute ?? null }
    Object.defineProperty(reply, 'about', { value: about, enumerable: false })
    // answer.suggest(): other questions the store can answer about the same subject.
    Object.defineProperty(reply, 'suggest', { value: (limit = 5) => (reply.subject ? this.suggest(reply.subject, { limit, after: reply }) : []), enumerable: false })
    // answer.ask('and in February?') keeps the context of this answer.
    Object.defineProperty(reply, 'ask', { value: (next, options = {}) => this.ask(next, { ...options, after: reply }), enumerable: false })
    return reply
  }

  /** Teach ask a wording: teach('boss', 'manager'). Takes a few words or a whole question; returns the phrase learned. */
  teach(wording, attribute, { source } = {}) {
    return this.call('teach', { wording, attribute, source }).learned
  }

  /** Forget a taught wording. Returns whether it was known. */
  unteach(wording) {
    return this.call('unteach', { wording }).forgotten
  }

  /** Every taught wording, as { wording: attribute }. */
  /** What is stored that bears on a request, as text for a language model's prompt. '' when nothing is known. */
  context(request, { maxChars = 1600, now } = {}) {
    return this.call('context', { message: request, max_chars: maxChars, now })
  }

  /** Questions the store can answer, newest facts first. about: a subject, or the words typed so far. */
  suggest(about = '', { limit = 5, after } = {}) {
    const skip = after && after.subject && after.attribute ? { subject: after.subject, attribute: after.attribute } : undefined
    return this.call('suggest', { about, limit, after: skip })
  }

  wordings() {
    return Object.fromEntries(this.call('wordings').map(w => [w.wording, w.attribute]))
  }

  /** In plain words: what is believed, since when, on whose word, and which claims were not believed. */
  why(subject, attribute) {
    if (this.many(attribute) === undefined) return 'nothing recorded'
    const answer = this.call('fact', { subject, attribute })
    const lines = (answer.facts ?? []).map(f => `${f.value}: since ${f.valid_from}, from ${f.trust} (${f.source || 'no source given'})`)
    for (const d of answer.disputed_by ?? []) {
      lines.push(`not believed: ${d.value}, from ${d.trust} (${d.source || 'no source given'}): ${d.rule.replace('held: ', '')}`)
    }
    return lines.join('\n') || 'nothing recorded'
  }

  /** Store a document, or a new version of it. Returns its version number. */
  save(name, text, { files, source, trust = 'document' } = {}) {
    return this.call('store', { name, text, files, source, trust }).version
  }

  /**
   * Store a PDF or a plain text file as a document. Returns its version number.
   * A PDF is read page by page, and `search` results from it carry the page
   * number. A scanned page is a picture and has no text to read.
   */
  saveFile(path, { name, source, trust = 'document' } = {}) {
    return this.call('store', { file: String(path), name, source, trust }).version
  }

  /** Notes that may be out of date, as { name: ['src/export.ts changed', ...] }. */
  stale() {
    return Object.fromEntries(this.call('stale').map(n => [n.name, n.because]))
  }

  /** Say a note still holds: record its linked files as they are now. */
  confirm(name) {
    return this.call('confirm', { name }).linked_files
  }

  /** The passages that best match a question, best first, as text. */
  find(query, { limit = 5 } = {}) {
    return (this.call('search', { query, limit }).results ?? []).map(r => r.text)
  }

  // ---- the full tools, as an agent sees them ----

  /** Save a document ({name, text}) or a fact ({subject, attribute, value}). */
  store(args) { return this.call('store', args) }
  /** Find passages by keywords or meaning. */
  search(query, options = {}) { return this.call('search', { ...options, query }) }
  /** Find passages containing an exact piece of text, ignoring case. */
  grep(text, options = {}) { return this.call('grep', { ...options, text }) }
  /** Return a document in full, or one earlier version of it. */
  read(name, options = {}) { return this.call('read', { ...options, name }) }
  /** What is true now. With no arguments, lists the attribute catalogue. */
  fact(subject, attribute) { return this.call('fact', { subject, attribute }) }
  /** Every value with the period it was true. Options: `at`, `as_of_write`. */
  timeline(subject, attribute, options = {}) { return this.call('timeline', { ...options, subject, attribute }) }
  /** List open disputes, or settle one with {held_id, accept}. */
  resolve(args = {}) { return this.call('resolve', args) }
  /** List recent writes, or take one back with {write}. */
  undo(args = {}) { return this.call('undo', args) }
  /** Permanently remove a document ({name}) or a subject ({subject}). */
  forget(args) { return this.call('forget', args) }
}

module.exports = { Memory }
