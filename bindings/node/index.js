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
  }

  call(tool, args = {}) {
    const given = Object.fromEntries(Object.entries(args).filter(([, v]) => v !== undefined && v !== null))
    return JSON.parse(this.native.call(tool, JSON.stringify(given)))
  }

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
