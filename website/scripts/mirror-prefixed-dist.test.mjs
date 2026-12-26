// Run: node --test scripts/mirror-prefixed-dist.test.mjs (from website/)
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

const script = fileURLToPath(new URL('./mirror-prefixed-dist.mjs', import.meta.url))
const buildFiles = {
  'index.html': '<script src="./assets/app.js"></script>',
  'version.json': '{"build":"test"}',
  'assets/app.js': 'console.log("test")',
  'assets/app.css': 'body {}',
  'images/auth_bg.svg': '<svg/>',
  'logo/decision-engine-light.svg': '<svg/>',
  'favicon.svg': '<svg/>',
}

function fixture(t) {
  const dir = mkdtempSync(path.join(os.tmpdir(), 'mirror-prefixed-dist-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  const dist = path.join(dir, 'dist')
  const scripts = path.join(dir, 'scripts')
  mkdirSync(scripts, { recursive: true })
  copyFileSync(script, path.join(scripts, 'mirror-prefixed-dist.mjs'))
  for (const [name, content] of Object.entries(buildFiles)) {
    const filename = path.join(dist, name)
    mkdirSync(path.dirname(filename), { recursive: true })
    writeFileSync(filename, content)
    if (/^(images\/|logo\/|favicon\.svg$)/.test(name)) {
      const publicFile = path.join(dir, 'public', name)
      mkdirSync(path.dirname(publicFile), { recursive: true })
      writeFileSync(publicFile, content)
    }
  }
  return {
    dist,
    run(basePath) {
      const env = { ...process.env }
      if (basePath === undefined) delete env.VITE_DASHBOARD_BASE_PATH
      else env.VITE_DASHBOARD_BASE_PATH = basePath
      return spawnSync(process.execPath, [path.join(scripts, 'mirror-prefixed-dist.mjs')], {
        env,
        encoding: 'utf8',
      })
    },
  }
}

function snapshot(dir, relative = '') {
  const files = {}
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const fullPath = path.join(dir, entry.name)
    const name = path.posix.join(relative, entry.name)
    if (entry.isDirectory()) Object.assign(files, snapshot(fullPath, name))
    else if (entry.isFile()) files[name] = readFileSync(fullPath, 'utf8')
  }
  return files
}

for (const basePath of [
  '/assets/',
  '/assets/dashboard/',
  '/images/',
  '/logo/view/',
  '/favicon.svg/',
  '/index.html/',
  '/version.json/',
]) {
  test(`rejects a base path colliding with build output: ${basePath}`, (t) => {
    const { dist, run } = fixture(t)
    const before = snapshot(dist)
    const result = run(basePath)
    assert.notEqual(result.status, 0)
    assert.match(result.stderr, /Dashboard base path.*conflicts with Vite build output/)
    assert.deepEqual(snapshot(dist), before)
  })
}

for (const [basePath, prefix] of [
  [undefined, 'decision-engine'],
  ['/dashboard/', 'dashboard'],
  ['/portal/tools/', 'portal/tools'],
]) {
  test(`mirrors static files at ${prefix} and on a repeat run`, (t) => {
    const { dist, run } = fixture(t)
    for (let attempt = 0; attempt < 2; attempt++) {
      const result = run(basePath)
      assert.equal(result.status, 0, result.stderr)
      assert.deepEqual(snapshot(path.join(dist, prefix)), buildFiles)
    }
    for (const [name, content] of Object.entries(buildFiles)) {
      assert.equal(readFileSync(path.join(dist, name), 'utf8'), content)
    }
  })
}

test('root base path does not create a mirror', (t) => {
  const { dist, run } = fixture(t)
  const result = run('/')
  assert.equal(result.status, 0, result.stderr)
  assert.deepEqual(snapshot(dist), buildFiles)
})
