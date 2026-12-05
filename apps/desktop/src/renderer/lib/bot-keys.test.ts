import assert from 'node:assert/strict'
import { test } from 'node:test'
import { nth, stepped } from './bot-keys.ts'

test('stepping moves one place and stops at the ends', () => {
  const list = ['a', 'b', 'c']
  assert.equal(stepped(list, 0, 1), 'b')
  assert.equal(stepped(list, 2, 1), 'c')
  assert.equal(stepped(list, 0, -1), 'a')
  assert.equal(stepped(list, -1, 1), 'a')
  assert.equal(stepped(list, -1, -1), 'c')
  assert.equal(stepped([], 0, 1), undefined)
})

test('a number picks that place, and 9 the last', () => {
  const list = ['a', 'b', 'c']
  assert.equal(nth(list, 1), 'a')
  assert.equal(nth(list, 3), 'c')
  assert.equal(nth(list, 4), undefined)
  assert.equal(nth(list, 9), 'c')
  assert.equal(nth(list, 0), undefined)
  assert.equal(nth([], 9), undefined)
})
