export const meta = {
  name: 'feature',
  description: 'Each change is planned by the architect, built in its own worktree, reviewed until clean, documented once, then gated by just ci',
  whenToUse: "One or several changes to build, run side by side. Args: the asks in plain words, or { features: [{ slug, type, ask }], base }; base 'origin/release/<major>.x' patches a published line, and each change then reaches main as far as main still needs it; a fix on main for a security or data defect the published line holds reaches that line the same way, and a change to the docs site every documented line. A feat never starts on a line.",
  phases: [
    { title: 'Intake', detail: 'the asks become one named change each' },
    { title: 'Plan', detail: 'the architect designs each change and edits nothing', model: 'claude-opus-5-6' },
    { title: 'Build', detail: 'a builder applies each plan in a worktree of its own', model: 'claude-opus-5-6' },
    { title: 'Review', detail: 'a reviewer reads each diff; a blind spot returns to the architect', model: 'claude-opus-5-6' },
    { title: 'Close', detail: 'a reviewer reads the whole branch once the review is clean', model: 'claude-opus-5-6' },
    { title: 'Document', detail: 'written once from the plan, read once for accuracy', model: 'claude-opus-5-6' },
    { title: 'Gate', detail: 'just ci, one checkout at a time', model: 'claude-opus-5-6' },
    { title: 'Port', detail: "a change to a release line reaches main, a security fix on main reaches the line, a change to the docs site every documented line: the architect judges each commit against the target's code, and the same circuit builds what it still needs", model: 'claude-opus-5-6' },
  ],
}

// A round that finds something is followed by another; past this many the
// architect redesigns what the rounds keep hitting, once. Only a round that
// finds something counts toward the cap, so a clean review always gets its close.
const ROUNDS_BEFORE_REDESIGN = 3
const FINDING_ROUNDS_AT_MOST = 7

const CONTAINER = 'nestrs-dev-1'
const MOUNT = '/workspaces/nestrs'
const LIVE_LOCK = '/tmp/nestrs-live.lock'

const FEATURES = {
  type: 'object',
  properties: {
    features: {
      type: 'array',
      items: {
        type: 'object',
        properties: {
          slug: { type: 'string', description: 'kebab-case, stating what is now true, unique in this run' },
          type: { type: 'string', enum: ['feat', 'fix', 'refactor', 'perf', 'docs', 'test', 'build', 'chore'] },
          ask: { type: 'string', description: "the owner's ask for this change, complete, in their words" },
        },
        required: ['slug', 'type', 'ask'],
      },
    },
    base: { type: 'string', description: "the branch the owner names to start from, as origin/release/<major>.x for a published line; empty for main" },
  },
  required: ['features', 'base'],
}

const LOTS = {
  type: 'array',
  description: 'one commit each, in the order they apply',
  items: {
    type: 'object',
    properties: {
      title: { type: 'string', description: 'the Conventional Commit subject' },
      read: { type: 'array', items: { type: 'string' }, description: 'path:lines the builder reads' },
      changes: { type: 'string', description: 'the edits, precise enough to apply without deciding anything' },
      tests: { type: 'string', description: 'the test written first and what it asserts' },
      mutant: { type: 'string', description: 'the mutation of the finished code the test must kill' },
    },
    required: ['title', 'read', 'changes', 'tests', 'mutant'],
  },
}

const DECISIONS = {
  type: 'array',
  items: {
    type: 'object',
    properties: { what: { type: 'string' }, value: { type: 'string', description: "the value of AGENTS.md that decided" } },
    required: ['what', 'value'],
  },
}

const PLAN = {
  type: 'object',
  properties: {
    stop: { type: 'string', description: "empty, or what only the owner may decide and why AGENTS.md does not decide it" },
    behaviour: { type: 'string', description: 'what the change must do, as sentences checked against the code, with no reasoning' },
    files: { type: 'array', items: { type: 'string' }, description: 'every source file the change edits or creates' },
    lots: LOTS,
    family: { type: 'string', description: 'the members the change reaches and what each takes' },
    docs: { type: 'string', description: 'each page, rustdoc item, changelog entry, rule or decision owed, and what it must say' },
    decisions: DECISIONS,
    left_out: { type: 'string', description: 'what the plan does not cover, and what closing it takes' },
    published: {
      type: 'object',
      description: 'for a defect fixed from main: whether the published line, the highest origin/release/<major>.x, holds it too',
      properties: {
        line: { type: 'string', description: 'origin/release/<major>.x, or empty when none exists' },
        holds: { type: 'string', enum: ['no', 'security', 'defect'], description: 'security covers a data-integrity defect too; no for a change that fixes nothing' },
        reason: { type: 'string', description: "what in the line's code says so, file and line" },
      },
      required: ['line', 'holds', 'reason'],
    },
    site: {
      type: 'array',
      items: { type: 'string' },
      description: "for a change to what builds, joins, links or paints the docs site's lines (manifests-ci.md, Release): every documented line, each origin/release/<major>.x whose head holds docs/src/run.mjs; empty otherwise",
    },
  },
  required: ['stop', 'behaviour', 'files', 'lots', 'family', 'docs', 'decisions', 'left_out', 'published', 'site'],
}

const ADDENDUM = {
  type: 'object',
  properties: {
    stop: { type: 'string', description: "empty, or what only the owner may decide and why AGENTS.md does not decide it" },
    behaviour: { type: 'string', description: 'the sentences added to the stated behaviour' },
    lots: LOTS,
    docs: { type: 'string', description: 'what the documentation outline gains; empty when nothing' },
    decisions: DECISIONS,
    rejected: { type: 'string', description: 'findings that are wrong, each with the code that says so' },
  },
  required: ['stop', 'behaviour', 'lots', 'docs', 'decisions', 'rejected'],
}

const BUILT = {
  type: 'object',
  properties: {
    done: { type: 'boolean' },
    head: { type: 'string', description: 'git rev-parse HEAD of the worktree once committed' },
    checks: { type: 'string', description: 'each command run and its summary line' },
    notes: { type: 'string', description: 'everything not done as planned, and why; a stop when the behaviour asked looks wrong' },
  },
  required: ['done', 'head', 'checks', 'notes'],
}

const FINDINGS = {
  type: 'object',
  properties: {
    head: { type: 'string', description: 'git rev-parse HEAD of the worktree as reviewed' },
    findings: {
      type: 'array',
      items: {
        type: 'object',
        properties: {
          class: { type: 'string', enum: ['defect', 'blind spot', 'prose'] },
          file: { type: 'string' },
          line: { type: 'integer' },
          summary: { type: 'string' },
          scenario: { type: 'string', description: 'inputs or code that compiles, then the wrong outcome' },
        },
        required: ['class', 'file', 'line', 'summary', 'scenario'],
      },
    },
  },
  required: ['head', 'findings'],
}

const ARCHITECT = { agentType: 'architect', model: 'claude-opus-5-6', effort: 'max' }
const BUILDER = { agentType: 'builder', model: 'claude-opus-5-6', effort: 'high' }
const REVIEWER = { agentType: 'reviewer', model: 'claude-opus-5-6', effort: 'xhigh' }

// The stem of a path, so two plans naming one file in two spellings still meet.
const source = file => file.replace(/^\.\//, '').replace(/:.*$/, '')
const isCode = file => /\.rs$/.test(file) && /^(crates|demo|bench)\//.test(file)
const actionable = findings => findings.filter(f => f.class !== 'prose')
const listed = findings => JSON.stringify(findings, null, 2)
// An architect writing "No stop" in the field has raised none: only a stop with something to decide halts a change.
const stopped = stop => Boolean(stop && stop.trim()) && !/^\s*no stop\b/i.test(stop)
const LINE = /^(origin\/)?release\/\d+\.x$/
// One spelling per line, so a line named twice is ported to once and stacks on itself.
const lineRef = line => `origin/${line.replace(/^origin\//, '')}`
const short = branch => branch.replace(/^origin\/(release\/)?/, '').replace(/^release\//, '')

phase('Intake')
let features = args && args.features
let named = args && args.base
if (!features) {
  if (typeof args !== 'string' || !args.trim()) {
    throw new Error('feature takes the asks in plain words, or { features: [{ slug, type, ask }] }')
  }
  const intake = await agent(`Split the owner's message into the changes it asks for, one entry each, without adding, merging or interpreting any: two asks that cannot ship apart are one change. Keep each ask whole, in the owner's words. When the message names a published line to patch (7.x, release/7.x), base is origin/release/<major>.x; otherwise it is empty. Read nothing and edit nothing.

The message:
${args}`, { label: 'intake', phase: 'Intake', schema: FEATURES, model: 'claude-opus-5-6', effort: 'low' })
  if (!intake) throw new Error('the asks could not be read')
  features = intake.features
  named = intake.base
}
const base = (named && named.trim()) || 'main'
log(`${features.length} change(s) from ${base}: ${features.map(f => f.slug).join(', ')}`)

// A published line takes fixes only (manifests-ci.md, Semver): a feature waits for main.
const refused = f => LINE.test(base) && f.type === 'feat'

phase('Plan')
const plans = await parallel(features.map(f => () => refused(f) ? Promise.resolve(null) :
  agent(`Design this change to nestrs, on ${base} as it stands. The owner's ask:

${f.ask}

Read ROADMAP.md before designing a capability, and the entry of .claude/decisions/ a rule cites before proposing what it may have refused.${LINE.test(base) ? '' : ' For a defect, read the published line (the highest origin/release/<major>.x) and say in published whether it holds the defect too.'} For a change to the docs site itself, list in site every documented line.`,
    { label: `plan:${f.slug}`, phase: 'Plan', schema: PLAN, ...ARCHITECT })))

// Changes editing one source file run one after the other, the later on the
// earlier's branch; the others run side by side.
const chains = []
features.forEach((feature, i) => {
  const plan = plans[i]
  const files = new Set(plan ? plan.files.map(source).filter(isCode) : [])
  const meeting = chains.filter(c => [...files].some(file => c.files.has(file)))
  const chain = meeting[0] || { files: new Set(), items: [] }
  if (!meeting.length) chains.push(chain)
  for (const other of meeting.slice(1)) {
    other.files.forEach(file => chain.files.add(file))
    chain.items.push(...other.items)
    chains.splice(chains.indexOf(other), 1)
  }
  files.forEach(file => chain.files.add(file))
  chain.items.push({ feature, plan })
})
const width = chains.length
log(`${width} worktree(s) at a time`)

const run = async ({ feature, plan }, from) => {
  const slug = feature.slug
  const branch = `${feature.type}/${slug}`
  const outcome = { slug, branch, base: from, status: 'failed', plan, decisions: [], rounds: 0, checks: [], notes: [], prose: [] }
  if (refused(feature)) return { ...outcome, status: 'stopped', notes: [`a feat never starts on the published line ${base}, which takes fixes only: run it from main`] }
  if (!plan) return { ...outcome, notes: ['the architect returned no plan'] }
  outcome.decisions.push(...plan.decisions)
  if (stopped(plan.stop)) return { ...outcome, status: 'stopped', notes: [plan.stop] }

  const tree = `.claude/worktrees/${slug}`
  const target = `/home/vscode/target-${slug}`
  const inContainer = `docker exec -w ${MOUNT}/${tree} ${CONTAINER} sh -c 'J=$(( $(nproc) / ${width} )); [ "$J" -ge 2 ] || J=2; export CARGO_TARGET_DIR="${target}" CARGO_BUILD_JOBS="$J" NEXTEST_TEST_THREADS="$J" NEXTEST_STATUS_LEVEL=fail NEXTEST_FINAL_STATUS_LEVEL=fail NEXTEST_HIDE_PROGRESS_BAR=1; <command>'`
  const workshop = `Your worktree is ${tree}, on the branch ${branch}: work nowhere else, and leave the main checkout as it is. Every cargo and just command runs as
${inContainer}
(under demo/, from ${MOUNT}/${tree}/demo). A command reaching Postgres, Valkey or S3 — an e2e suite, \`just test\`, \`just ci\` — is written \`flock ${LIVE_LOCK} <command>\`.
Every commit is signed, since main refuses an unsigned one: after each commit, \`git cat-file commit HEAD\` holds a \`gpgsig\` header. One that does not stops your work, reported with the error, and is never retried unsigned.`
  let behaviour = plan.behaviour
  let docs = plan.docs
  const build = async (label, phaseName, brief) => {
    const built = await agent(`${brief}\n\n${workshop}`, { label: `${label}:${slug}`, phase: phaseName, schema: BUILT, ...BUILDER })
    if (built) {
      outcome.checks.push(built.checks)
      if (built.notes) outcome.notes.push(built.notes)
    }
    return built
  }

  const first = await build('build', 'Build', `Create your worktree first: git worktree add ${tree} -b ${branch} ${from}. Then apply this plan, lot by lot, one commit each.

The owner's ask:
${feature.ask}

The behaviour to reach:
${behaviour}

The family:
${plan.family}

The lots:
${listed(plan.lots)}

Write no page under docs/, no changelog entry, no rule and no decision: they are written once the code is clean. Rustdoc on what you add is yours.`)
  if (!first || !first.done) return { ...outcome, notes: [...outcome.notes, 'the build did not finish'] }

  let since = from
  let closing = false
  let closedOnce = false
  let found = 0
  let redesigned = false
  while (true) {
    if (found === FINDING_ROUNDS_AT_MOST) return { ...outcome, status: 'not converged' }
    outcome.rounds += 1
    const whole = closing && !closedOnce
    const scope = whole
      ? `the whole branch: git diff ${from}...HEAD`
      : `the commits since ${since}, which the rounds before did not read: git diff ${since}..HEAD, and whatever they touch or contradict anywhere in the branch (git diff ${from}...HEAD)`
    const review = await agent(`Review the branch ${branch} in the worktree ${tree}. This round reads ${scope}. Leave out *.md and *.mdx: the documentation is not written yet.

What the change must do:
${behaviour}`,
      closing
        ? { label: `close:${slug}:${outcome.rounds}`, phase: 'Close', schema: FINDINGS, agentType: 'reviewer', model: 'claude-opus-5-6', effort: 'high' }
        : { label: `review:${slug}:${outcome.rounds}`, phase: 'Review', schema: FINDINGS, ...REVIEWER })
    if (!review) return { ...outcome, notes: [...outcome.notes, `review round ${outcome.rounds} returned nothing`] }
    if (closing) closedOnce = true
    outcome.prose.push(...review.findings.filter(f => f.class === 'prose'))
    const open = actionable(review.findings)
    if (!open.length) {
      since = review.head
      if (closing) break
      closing = true
      continue
    }
    found += 1
    const redesign = found >= ROUNDS_BEFORE_REDESIGN && !redesigned
    if (redesign) redesigned = true
    const blind = redesign ? open : open.filter(f => f.class === 'blind spot')
    let defects = redesign ? [] : open.filter(f => f.class === 'defect')
    let lots = []
    if (blind.length) {
      const addendum = await agent(`A review of the branch ${branch}, in the worktree ${tree}, found what its plan never designed. Design these points alone, on the branch as it stands (git diff ${from}...HEAD).${redesign ? ` ${found} rounds each found something: the fixes are not converging. Find what they keep hitting, and first ask whether it should exist: a check or a mechanism restating what a library, a tool or the framework already decides is deleted, and that decision's output is checked instead. Otherwise design it once, structurally, rather than point by point.` : ''}

What the change must do so far:
${behaviour}

The findings:
${listed(blind)}`, { label: `replan:${slug}:${outcome.rounds}`, phase: 'Plan', schema: ADDENDUM, ...ARCHITECT })
      if (!addendum) return { ...outcome, notes: [...outcome.notes, 'the architect returned no plan for a blind spot'] }
      outcome.decisions.push(...addendum.decisions)
      if (addendum.rejected) outcome.notes.push(`rejected in review: ${addendum.rejected}`)
      if (stopped(addendum.stop)) return { ...outcome, status: 'stopped', notes: [...outcome.notes, addendum.stop] }
      behaviour = `${behaviour}\n${addendum.behaviour}`
      if (addendum.docs) docs = `${docs}\n${addendum.docs}`
      lots = addendum.lots
    }
    if (lots.length || defects.length) {
      const fixed = await build('fix', 'Build', `A review of your branch found the following. Fix each with a test that fails first, one commit per lot or per defect; the fix covers its cause and its family.

What the change must do:
${behaviour}
${lots.length ? `\nLots the architect designed for what the plan had not covered:\n${listed(lots)}\n` : ''}${defects.length ? `\nDefects, where the code misses the behaviour above:\n${listed(defects)}\n` : ''}
Write no page under docs/, no changelog entry, no rule and no decision.`)
      if (!fixed || !fixed.done) return { ...outcome, notes: [...outcome.notes, `the fixes of round ${outcome.rounds} did not finish`] }
    }
    since = review.head
  }

  const code = await build('document', 'Document', `The code of your branch is reviewed and clean: change no behaviour. Write its documentation once, from this outline, each statement checked against the code as it is (docs/STYLE.md; the changelog names no release number):

${docs}

${outcome.prose.length ? `Then fix this prose the reviews set aside, in one sweep:\n${listed(outcome.prose)}\n\n` : ''}Commit the documentation apart from the code. Run no npm: the site's build is Docs / build's, on the pull request.`)
  if (!code || !code.done) return { ...outcome, status: 'undocumented' }
  const reading = await agent(`Read the documentation the last commit(s) of the branch ${branch} added, in the worktree ${tree}: git diff ${since}..HEAD, the *.md, *.mdx and rustdoc alone. One question: does each statement say what the code does? Report only a statement the code contradicts, a snippet that would not compile, or a behaviour of the change no page states — each as a 'defect'. Style, wording and length are not findings.

What the change does:
${behaviour}`, { label: `read:${slug}`, phase: 'Document', schema: FINDINGS, ...REVIEWER, effort: 'high' })
  const untrue = reading ? reading.findings.filter(f => f.class === 'defect') : []
  if (untrue.length) {
    await build('correct', 'Document', `A reading of your documentation found statements the code contradicts. Correct each, and its copies, in one commit; change no behaviour. This is the last pass: it is not read again.

${listed(untrue)}`)
  }

  const gate = await build('gate', 'Gate', `Your branch is reviewed and documented. Run the gate: flock ${LIVE_LOCK} just ci${[...plan.files].some(f => source(f).startsWith('demo/')) ? `, then demo's own from ${MOUNT}/${tree}/demo: just lint, then flock ${LIVE_LOCK} just test unit and flock ${LIVE_LOCK} just test e2e (a bare just test there lists its recipes and runs nothing; just lint needs this tree's own nestrs first on PATH, from cargo build -p nest-rs-cli)` : ''}. A red check is this change's: fix its cause, commit, and run the gate again until it is green; report done only then, with each command's summary line. Once green, remove the worktree's target directory (rm -rf ${target}, in the container), and leave the worktree and its branch.`)
  if (!gate || !gate.done) return { ...outcome, status: 'red' }
  return { ...outcome, status: 'ready', head: gate.head, left_out: plan.left_out, behaviour }
}

// A change to a published line reaches main, and a security fix on main the line,
// as far as the target still holds what it changes (manifests-ci.md, Release):
// judged commit by commit, never by default.
const PORT = {
  type: 'object',
  properties: {
    ...PLAN.properties,
    commits: {
      type: 'array',
      description: "every commit of the line's branch, oldest first",
      items: {
        type: 'object',
        properties: {
          sha: { type: 'string' },
          subject: { type: 'string' },
          take: { type: 'string', enum: ['carry', 'adapt', 'drop'] },
          reason: { type: 'string', description: "what in the target's code decides it, file and line" },
        },
        required: ['sha', 'subject', 'take', 'reason'],
      },
    },
  },
  required: [...PLAN.required, 'commits'],
}

// source: a 'ready' outcome; target: where its commits go, main or a published
// line, or a port earlier in the chain stacked on it; named: the target's line.
const port = async (source, item, target, named, site) => {
  const slug = `${item.feature.slug}-on-${short(named)}`
  const plan = await agent(`The change ${source.branch} is built, reviewed and gated on ${base}: its commits are git log --reverse ${source.base}..${source.head}. Decide what of the change ${named} still needs, and design that, on ${target} as it stands.

Judge each commit against ${named}'s code, never ${short(base)}'s, and read that code before deciding:
- carry: ${named} holds what the commit changes as ${short(base)} did, and it applies;
- adapt: ${named} holds the same defect or need in code that has moved;
- drop: ${named} does not hold what it changes (a backend, a library, an API or a code path absent there, a defect already fixed another way), or the commit belongs to ${short(base)} alone (its version, its lockfile, its release notes, work ${named} does not ship).
Every take names what in ${named}'s code decides it. A fix ${named} still needs is never dropped for being hard to adapt.${site ? `
The change touches the docs site, which reaches every documented line (manifests-ci.md, Release; decisions/docs-line-per-branch.md, 2026-12-06). For its site part alone: what builds, joins, links or paints the lines, the site's npm manifests and lockfile included, is code and a lot, never a documentation commit; what of it tells ${short(base)}'s own release, as that entry draws it, is dropped. Every other commit is judged by the takes above.` : ''}

Lots: one per commit carried or adapted, in ${short(base)}'s order. A carried one is \`git cherry-pick -x <sha>\`; an adapted one is \`git cherry-pick -x <sha>\` resolved to ${named}'s code, its body saying what differs. Its tests are the commit's own, made to pass on ${named}. Documentation commits are not lots: what ${named}'s pages, rustdoc and changelog owe goes in docs. Nothing taken: lots stays empty, and the change ends there. Leave published as no.

The owner's ask on ${short(base)}:
${item.feature.ask}

What the change does there:
${source.behaviour}`, { label: `port:${item.feature.slug}:${short(named)}`, phase: 'Port', schema: PORT, ...ARCHITECT })
  if (!plan) return { slug, status: 'failed', notes: ['the architect returned no port plan'] }
  if (stopped(plan.stop)) return { slug, status: 'stopped', commits: plan.commits, decisions: plan.decisions, notes: [plan.stop] }
  if (!plan.lots.length) return { slug, status: 'not needed', commits: plan.commits, decisions: plan.decisions }
  const ported = await run({ feature: { ...item.feature, slug, ask: `Bring ${source.branch}, from ${short(base)}, to ${named}, as far as ${named} still needs it.\n\n${item.feature.ask}` }, plan }, target)
  return { ...ported, commits: plan.commits }
}

const results = await parallel(chains.map(chain => async () => {
  const done = []
  let from = base
  const onto = {}
  for (const item of chain.items) {
    const held = done.find(d => d.status !== 'ready')
    if (held) {
      done.push({ slug: item.feature.slug, status: 'held', notes: [`edits files ${held.slug} edits, which did not finish (${held.status})`], plan: item.plan })
      continue
    }
    let result
    try {
      result = await run(item, from)
    } catch (error) {
      result = { slug: item.feature.slug, status: 'failed', notes: [String(error)], plan: item.plan }
    }
    done.push(result)
    if (result.status !== 'ready') continue
    from = result.branch
    const published = item.plan && item.plan.published
    const own = LINE.test(base) ? lineRef(base) : null
    const siteLines = ((item.plan && item.plan.site) || []).filter(line => LINE.test(line)).map(lineRef)
    const site = siteLines.filter(line => line !== own)
    const security = !own && published && published.holds === 'security' && LINE.test(published.line) ? [lineRef(published.line)] : []
    const targets = [...new Set([...(own ? ['main'] : []), ...security, ...site])]
    result.ports = []
    for (const named of targets) {
      let ported
      try {
        ported = await port(result, item, onto[named] || named, named, siteLines.length > 0)
      } catch (error) {
        ported = { slug: `${item.feature.slug}-on-${short(named)}`, status: 'failed', notes: [String(error)] }
      }
      result.ports.push({ line: named, ...ported })
      if (ported.status === 'ready') onto[named] = ported.branch
    }
  }
  return done
}))

return {
  changes: results.filter(Boolean).flat(),
  lead: `Report to the owner in short, plain French: per change its status, its branch and the branch it starts from (a change stacked on another merges after it), the decisions taken with the value that decided each, every stop awaiting them, each gate's summary lines, and what is not done (left_out, notes, the docs site's build, which Docs / build runs on the pull request). A change carrying ports (a change on a release line ported to main, a security fix on main ported to the published line, a change to the docs site ported to every documented line) gives, per port, each commit's take with its reason, every drop included; a line's pull request merges first. A fix on main whose plan says the published line holds a defect that is not security (published.holds 'defect') is named in one line with that line, for the owner to open an issue or not. Save each plan under the plans folder outside the repository. Remove the worktree of each 'ready' change and port (git worktree remove .claude/worktrees/<slug>); leave the others for inspection and name them.`,
}
