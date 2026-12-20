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

test('a PDF is stored page by page', () => {
  const memory = new Memory(join(folder, 'pdf.db'))
  const handbook = join(__dirname, '..', '..', '..', 'tests', 'data', 'handbook.pdf')
  assert.equal(memory.saveFile(handbook), 1)
  assert.equal(memory.saveFile(handbook), 1)
  assert.deepEqual(memory.find('paid leave'), ['Leave\nEmployees receive 25 days of paid leave each year.'])
  const hit = memory.search('paid leave').results[0]
  assert.deepEqual([hit.item, hit.page], ['handbook.pdf', 2])
  assert.equal(memory.saveFile(handbook, { name: 'staff/handbook' }), 1)
  assert.throws(() => memory.saveFile(join(folder, 'missing.pdf')), /cannot read/)
})

test('context gathers what is known about the subject of a request', () => {
  const memory = new Memory(join(folder, 'context.db'))
  memory.set('Maya', 'diet', 'vegan')
  memory.add('Maya', 'allergy', 'peanuts')
  memory.set('Arjun', 'diet', 'omnivore')
  assert.equal(memory.context('Help me find recipes based on Maya'), 'Known about Maya:\n- allergy: peanuts\n- diet: vegan')
  assert.equal(memory.context('Help me find recipes based on Priya'), '')
})

test('suggested questions are ones the store answers', () => {
  const memory = new Memory(join(folder, 'suggest.db'))
  memory.set('Maya', 'diet', 'vegan')
  memory.set('Maya', 'city', 'Pune')
  memory.add('Maya', 'allergies', 'peanuts')
  assert.deepEqual(memory.suggest(), ["What are Maya's allergies?", "What is Maya's city?", "What is Maya's diet?"])
  assert.deepEqual(memory.suggest('what is may'), ["What is Maya's city?", "What is Maya's diet?"])
  const answer = memory.ask("What is Maya's diet?")
  assert.deepEqual(answer.suggest(), ["What are Maya's allergies?", "What is Maya's city?"])
  assert.equal(memory.ask(answer.suggest()[1]).values[0], 'Pune')
})

test('a fact read from a file follows the file', () => {
  const { mkdirSync, writeFileSync } = require('node:fs')
  const project = join(folder, 'project')
  mkdirSync(join(project, 'src'), { recursive: true })
  const here = process.cwd()
  process.chdir(project)
  try {
    writeFileSync('src/config.ts', 'export const PORT = 8080;\n')
    const memory = new Memory('probes.db')
    memory.set('orion', 'api_port', 8080, { readFrom: 'src/config.ts' })
    assert.equal(memory.get('orion', 'api_port'), '8080')
    writeFileSync('src/config.ts', 'export const PORT = 9090;\n')
    assert.equal(memory.get('orion', 'api_port'), '9090')
    assert.deepEqual(memory.history('orion', 'api_port').map((f) => f.value), ['8080', '9090'])
    writeFileSync('src/config.ts', 'export const API_PORT = 7000;\n')
    assert.equal(memory.get('orion', 'api_port'), '9090')
    assert.equal(memory.probes()[0].could_not_check, 'src/config.ts no longer says it the way it did')
    memory.set('orion', 'api_port', 7000, { readFrom: { file: 'src/config.ts', pattern: 'API_PORT = (\\d+)' } })
    assert.equal(memory.probes()[0].could_not_check, null)
  } finally {
    process.chdir(here)
  }
})

test('search by meaning, when a model is given', { skip: !process.env.KEPTDB_TEST_MODEL }, () => {
  const memory = new Memory(join(folder, 'meaning.db'), { model: process.env.KEPTDB_TEST_MODEL })
  memory.store({ name: 'handbook', source: 'test', text: 'Employees may work from home two days a week.\n\nThe canteen serves lunch at noon.' })
  assert.match(memory.search('remote working policy').results[0].text, /work from home/)
})
