'use strict'
// Checks for the Node.js package. Run with `npm test` after `npm run build`.
// No model is downloaded unless KEPTDB_TEST_MODEL names one.
const test = require('node:test')
const assert = require('node:assert/strict')
const { mkdtempSync, rmSync } = require('node:fs')
const { tmpdir } = require('node:os')
const { join } = require('node:path')
const { Memory } = require('..')

const folder = mkdtempSync(join(tmpdir(), 'keptdb-'))
test.after(() => rmSync(folder, { recursive: true, force: true }))

test('the short calls: set, add, get, history, save, find', () => {
  const memory = new Memory(join(folder, 'short.db'))
  memory.set('maya', 'city', 'Kochi', { since: '2024-01-10' })
  memory.set('maya', 'city', 'Pune', { since: '2025-06-01' })
  memory.add('maya', 'allergy', 'peanuts', { since: '2024-01-10' })
  memory.add('maya', 'allergy', 'shellfish', { since: '2025-01-01' })
  assert.equal(memory.get('maya', 'city'), 'Pune')
  assert.equal(memory.get('maya', 'city', { at: '2024-08-01' }), 'Kochi')
  assert.equal(memory.get('maya', 'employer'), null)
  assert.deepEqual(memory.get('maya', 'allergy').sort(), ['peanuts', 'shellfish'])
  assert.deepEqual(memory.history('maya', 'city').map(h => [h.value, h.until]), [['Kochi', '2025-06-01'], ['Pune', null]])
  assert.equal(memory.remove('maya', 'allergy', 'shellfish'), true)
  assert.deepEqual(memory.get('maya', 'allergy'), ['peanuts'])
  const guess = memory.set('maya', 'city', 'Paris', { since: '2026-01-01', trust: 'agent', source: 'a guess' })
  assert.equal(guess.held, true)
  assert.equal(memory.get('maya', 'city'), 'Pune')
  assert.match(memory.why('maya', 'city'), /^Pune: since 2025-06-01, from user .*\nnot believed: Paris, from agent \(a guess\): lower trust/)
  assert.equal(memory.ask('Is maya in Pune now?').yes, true)
  assert.deepEqual(memory.ask("What was maya's city in August 2024?").values, ['Kochi'])
  const then = memory.ask("What is maya's city?").ask('and in August 2024?')
  assert.deepEqual([then.values, then.via], [['Kochi'], 'context'])
  assert.deepEqual(then.ask('what about her allergies?').values, ['peanuts'])
  assert.equal(memory.teach('Where does maya stay?', 'city'), 'stay')
  assert.equal(memory.ask('Where does maya stay?').via, 'taught')
  assert.equal(memory.unteach('stay'), true)
  assert.throws(() => memory.add('maya', 'city', 'Goa'), /one value at a time/)
  assert.throws(() => memory.set('maya', 'allergy', 'dust'), /several values/)
  assert.equal(memory.save('notes', 'Maya likes long walks.\n\nHer dog is called Biscuit.'), 1)
  assert.deepEqual(memory.find('dog'), ['Her dog is called Biscuit.'])
})

test('a fact is replaced, kept in history, and guarded by trust', () => {
  const memory = new Memory(join(folder, 'facts.db'))
  const first = memory.store({
    subject: 'Asha', attribute: 'lives_in', value: 'Kochi', cardinality: 'one',
    definition: 'the city a person lives in', valid_from: '2024-01-10', trust: 'user', source: 'chat, January',
  })
  assert.equal(first.outcome, 'recorded')
  memory.store({ subject: 'Asha', attribute: 'lives_in', value: 'Pune', valid_from: '2025-06-01', trust: 'user', source: 'chat, June' })

  const now = memory.fact('Asha', 'lives_in')
  assert.deepEqual([now.status, now.values], ['found', ['Pune']])
  assert.deepEqual(memory.timeline('Asha', 'lives_in', { at: '2024-08-01' }).values, ['Kochi'])
  assert.equal(memory.fact('Asha', 'works_at').status, 'not_recorded')

  const weaker = memory.store({ subject: 'Asha', attribute: 'lives_in', value: 'Paris', valid_from: '2026-01-01', trust: 'web', source: 'a blog' })
  assert.equal(weaker.fact.held, true)
  const disputed = memory.fact('Asha', 'lives_in')
  assert.deepEqual([disputed.status, disputed.values], ['conflicting', ['Pune']])
  const open = memory.resolve().open_disputes
  assert.equal(open.length, 1)
  memory.resolve({ held_id: open[0].held.id, accept: false })
  assert.equal(memory.fact('Asha', 'lives_in').status, 'found')

  memory.undo({ write: 2 })
  assert.deepEqual(memory.fact('Asha', 'lives_in').values, ['Kochi'])

  assert.throws(() => memory.store({ subject: 'Asha', attribute: 'shoe_size', value: '7' }), /cardinality/)
})

test('documents keep versions and can be searched and forgotten', () => {
  const memory = new Memory(join(folder, 'documents.db'))
  memory.store({ name: 'handbook', text: 'Office hours are 9 to 5.\n\nLunch is at noon.', source: 'test' })
  const second = memory.store({ name: 'handbook', text: 'Office hours are 10 to 6.\n\nLunch is at noon.', source: 'test' })
  assert.equal(second.version, 2)
  assert.match(memory.read('handbook').text, /10 to 6/)
  assert.match(memory.read('handbook', { version: 1 }).text, /9 to 5/)
  const found = memory.search('office hours')
  assert.equal(found.status, 'found')
  assert.match(found.results[0].text, /10 to 6/)
  assert.equal(memory.grep('LUNCH').results.length, 1)

  const again = new Memory(join(folder, 'documents.db'))
  again.forget({ name: 'handbook' })
  assert.equal(again.grep('lunch').status, 'not_recorded')
})

test('search by meaning, when a model is given', { skip: !process.env.KEPTDB_TEST_MODEL }, () => {
  const memory = new Memory(join(folder, 'meaning.db'), { model: process.env.KEPTDB_TEST_MODEL })
  memory.store({ name: 'handbook', source: 'test', text: 'Employees may work from home two days a week.\n\nThe canteen serves lunch at noon.' })
  assert.match(memory.search('remote working policy').results[0].text, /work from home/)
})
