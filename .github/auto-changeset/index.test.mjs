import assert from 'node:assert/strict'
import test from 'node:test'
import { createGitHubClient } from './github.mjs'
import { backfillPullRequests, processPullRequest } from './index.mjs'

const repo = { id: 1, full_name: 'team/project', default_branch: 'main' }
const fork = { id: 2, full_name: 'contributor/project' }
const sha = 'a'.repeat(40)
const branch = 'feat/a+b'
const path = '.changeset/auto-pr-42.md'

function fixture(head = repo) {
  const run = {
    repository: repo, head_repository: head, head_branch: branch, head_sha: sha,
    pull_requests: head === repo ? [{ number: 42 }] : [],
  }
  const pr = {
    number: 42, title: 'New feature', state: 'open', labels: [],
    base: { repo, ref: 'main' }, head: { repo: head, ref: branch, sha },
  }
  const files = [{ filename: 'packages/editor/src/index.ts' }]
  const candidates = [pr]
  const writes = []
  const comments = []
  const content = new Map([['packages/editor/package.json', '{"name":"editor"}']])
  const ref = { object: { sha } }
  const client = createGitHubClient({
    repository: repo.full_name,
    async fetchImpl(url, { method = 'GET', body }) {
      const { pathname, searchParams } = new URL(url)
      const route = decodeURIComponent(pathname.replace('/repos/team/project', ''))
      if (method !== 'GET') {
        const data = JSON.parse(body)
        writes.push({ route, data })
        if (route === '/issues/42/comments') comments.push(data)
        return Response.json({ sha: 'new' })
      }
      if (route === '/pulls/42') return Response.json(pr)
      if (route === '/pulls') {
        assert.equal(searchParams.get('state'), 'open')
        assert.equal(searchParams.get('head'), `contributor:${branch}`)
        return Response.json(candidates)
      }
      if (route === '/pulls/42/files') return Response.json(files)
      if (route === '/issues/42/comments') return Response.json(comments)
      if (route.startsWith('/contents/')) {
        const text = content.get(route.slice('/contents/'.length))
        return text === undefined ? new Response(null, { status: 404 })
          : Response.json({ encoding: 'base64', content: Buffer.from(text).toString('base64') })
      }
      if (route === `/git/ref/heads/${branch}` || route === '/git/ref/heads/main') return Response.json(ref)
      if (route === `/git/commits/${sha}`) return Response.json({ tree: { sha: 'parent' } })
      assert.fail(`Unexpected GET ${route}`)
    },
  })
  return { run, client, pr, files, ref, candidates, content, writes }
}

test('missing intent is generated once, then label changes update only the automatic entry', async () => {
  const { run, client, pr, files, content, writes } = fixture()
  await processPullRequest(client, run)
  assert.deepEqual(writes.map(w => w.route), ['/git/blobs', '/git/trees', '/git/commits', `/git/refs/heads/${branch}`])
  assert.equal(writes[1].data.tree[0].path, path)
  assert.deepEqual(writes[2].data.parents, [sha])
  assert.equal(writes[3].data.force, false)
  files.push({ filename: path })
  for (const [labels, level] of [[[], 'patch'], [['release:minor'], 'minor'], [[], 'patch']]) {
    pr.labels = labels
    if (content.has(path)) await processPullRequest(client, run)
    const generated = writes.at(-4).data.content
    assert.equal(generated, `---\neditor: ${level}\n---\n\nNew feature (#42)\n`)
    content.set(path, generated)
    writes.length = 0
    await processPullRequest(client, run)
    assert.deepEqual(writes, [])
  }
  content.set(path, 'Manually edited')
  await processPullRequest(client, run)
  assert.deepEqual(writes, [])
})

test('a fork with no linked PR gets one reminder, never a repository write', async () => {
  const { client, run, candidates, pr, writes } = fixture(fork)
  candidates.push({ ...pr, number: 43, head: { ...pr.head, repo } })
  await processPullRequest(client, run)
  await processPullRequest(client, run)
  assert.deepEqual(writes.map(w => w.route), ['/issues/42/comments'])
  assert.match(writes[0].data.body, /please add a \.changeset/i)
})

test('ambiguous, stale or ineligible PRs cannot be modified', async () => {
  const ambiguous = fixture(fork)
  ambiguous.candidates.push({ ...ambiguous.pr, number: 43 })
  await processPullRequest(ambiguous.client, ambiguous.run)
  assert.deepEqual(ambiguous.writes, [])
  for (const change of [
    f => { f.pr.state = 'closed' },
    f => { f.pr.draft = true },
    f => { f.pr.head.sha = 'b'.repeat(40) },
    f => { f.pr.head.ref = 'other' },
    f => { f.pr.head.repo = fork },
    f => { f.pr.base.repo = fork },
    f => { f.pr.head.ref = f.run.head_branch = 'main' },
    f => { f.files.push({ filename: '.changeset/manual.md' }) },
  ]) {
    const f = fixture()
    change(f)
    await processPullRequest(f.client, f.run)
    assert.deepEqual(f.writes, [], String(change))
  }
})

test('a changed branch tip or missing source fails closed before creating blobs', async () => {
  const { client, run, ref, writes } = fixture()
  ref.object.sha = 'b'.repeat(40)
  await assert.rejects(processPullRequest(client, run), /head changed/)
  await assert.rejects(processPullRequest(client, { ...run, head_repository: null }), /source/)
  await assert.rejects(processPullRequest(client, { ...run, repository: fork }), /source/)
  assert.deepEqual(writes, [])
})

test('manual backfill still opens a separate PR for merged changes only', async () => {
  const { client, pr, writes } = fixture()
  await backfillPullRequests(client, [42])
  assert.deepEqual(writes, [])
  pr.merged_at = '2026-01-01T00:00:00Z'
  pr.merge_commit_sha = sha
  await backfillPullRequests(client, [42, 42], { runId: '123' })
  assert.deepEqual(writes.map(w => w.route), [
    '/git/refs', '/git/blobs', '/git/trees', '/git/commits', '/git/refs/heads/automation/changeset-backfill-123', '/pulls',
  ])
  assert.equal(writes.at(-1).data.base, 'main')
})
