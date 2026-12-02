import { strict as assert } from 'node:assert';
import { test } from 'node:test';
import { ExplanationSession } from '../src/explanation-session.ts';

test('follow-up carries the term and only complete rounds, including actual sources', () => {
  const session = new ExplanationSession(() => {});
  session.select('背压');
  const first = session.begin('first');
  assert.equal(first.term, '背压');
  assert.match(first.question, /定义.*说明.*例子/);
  const sources = [{ id: 's1', title: 'Reactive Streams', url: 'https://www.reactive-streams.org/' }];
  session.complete('first', { text: '背压是消费者调节生产速度的机制。', sources });
  const followup = session.begin('second', '举个队列的例子');
  assert.deepEqual(followup.history, [{ question: first.question, answer: '背压是消费者调节生产速度的机制。', sources }]);
  assert.equal(followup.question, '举个队列的例子');
});

test('stopped and failed answers stay visible but never enter complete context; old events cannot return', () => {
  const session = new ExplanationSession(() => {});
  session.select('背压');
  session.begin('first');
  session.receive({ request_id: 'first', kind: 'delta', delta: '部分回答' });
  session.stop();
  session.receive({ request_id: 'first', kind: 'delta', delta: '旧事件' });
  session.complete('first', { text: '迟到的完成', sources: [] });
  assert.equal(session.turns[0].state, 'stopped');
  assert.equal(session.turns[0].text, '部分回答');
  assert.deepEqual(session.begin('second', '再解释一次').history, []);
  session.receive({ request_id: 'second', kind: 'status', message: '搜索中' });
  assert.equal(session.turns[1].status, '搜索中');
  session.receive({ request_id: 'second', kind: 'status', message: '已切换备用搜索' });
  session.receive({ request_id: 'second', kind: 'delta', delta: '另一段部分内容' });
  session.fail('second', '备用搜索不可用');
  assert.deepEqual(session.turns[1].notices, ['已切换备用搜索']);
  assert.equal(session.turns[1].error, '备用搜索不可用');
  assert.deepEqual(session.begin('third', '重试').history, []);
  session.select('新选区');
  session.receive({ request_id: 'third', kind: 'delta', delta: '前一个词' });
  assert.deepEqual(session.turns, []);
  assert.equal(session.term, '新选区');
});

test('reset drops the old buffered tail and the replacement starts immediately', () => {
  const timers = new Set<() => void>();
  const session = new ExplanationSession(() => {}, flush => {
    timers.add(flush);
    return () => timers.delete(flush);
  });
  session.select('背压');
  session.begin('first');
  session.receive({ request_id: 'first', kind: 'delta', delta: '主用开头' });
  session.receive({ request_id: 'first', kind: 'delta', delta: '不该出现的尾块' });
  assert.equal(session.turns[0].text, '主用开头');
  session.receive({ request_id: 'first', kind: 'reset' });
  session.receive({ request_id: 'first', kind: 'delta', delta: '备用开头' });
  assert.equal(session.turns[0].text, '备用开头');
  for (const timer of [...timers]) timer();
  session.receive({ request_id: 'first', kind: 'delta', delta: '完整尾块' });
  session.complete('first', { text: '备用开头完整尾块', sources: [] });
  assert.equal(session.turns[0].text, '备用开头完整尾块');
  assert.equal(timers.size, 0);
});
