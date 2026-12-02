import { createChunkBatcher } from './stream-batcher.ts';

export type ExplainSource = { id: string; title: string; url: string; snippet?: string };
export type ExplanationEvent =
  | { request_id: string; kind: 'delta'; delta: string }
  | { request_id: string; kind: 'reset' }
  | { request_id: string; kind: 'status'; message: string }
  | { request_id: string; kind: 'sources'; sources: ExplainSource[] };
export type ExplainHistoryTurn = { question: string; answer: string; sources: ExplainSource[] };
export type ExplainResult = { text: string; sources: ExplainSource[] };
export type ExplanationTurn = {
  requestId: string;
  question: string;
  text: string;
  sources: ExplainSource[];
  state: 'running' | 'complete' | 'stopped' | 'failed';
  status: string;
  notices: string[];
  error: string;
};

const initialQuestion = '请用一句定义、简短说明和一个例子解释这个名词。';

// A selection owns its in-memory rounds. Only completed answers become context.
export class ExplanationSession {
  term = '';
  turns: ExplanationTurn[] = [];

  private changed: () => void;
  private schedule: ((flush: () => void) => (() => void)) | undefined;
  private chunks: ReturnType<typeof createChunkBatcher> | undefined;

  constructor(changed: () => void, schedule?: (flush: () => void) => (() => void)) {
    this.changed = changed;
    this.schedule = schedule;
  }

  select(term: string) {
    this.chunks?.discard();
    this.chunks = undefined;
    this.term = term;
    this.turns = [];
    this.changed();
  }

  begin(requestId: string, question = initialQuestion) {
    this.stop();
    const history = this.turns.filter(turn => turn.state === 'complete').map(turn => ({
      question: turn.question, answer: turn.text, sources: turn.sources,
    }));
    const turn: ExplanationTurn = {
      requestId,
      question,
      text: '',
      sources: [],
      state: 'running',
      status: '生成中…',
      notices: [],
      error: '',
    };
    this.turns.push(turn);
    this.startChunks(turn);
    this.changed();
    return { term: this.term, question, history };
  }

  complete(requestId: string, result: ExplainResult) {
    const turn = this.turns.find(turn => turn.requestId === requestId && turn.state === 'running');
    if (!turn) return;
    this.chunks?.close();
    this.chunks = undefined;
    turn.text = result.text;
    turn.sources = result.sources;
    turn.state = 'complete';
    turn.status = '';
    this.changed();
  }

  receive(event: ExplanationEvent) {
    const turn = this.turns.find(turn => turn.requestId === event.request_id && turn.state === 'running');
    if (!turn) return;
    if (event.kind === 'delta') {
      this.chunks?.push(event.delta);
      return;
    }
    if (event.kind === 'reset') {
      this.chunks?.discard();
      turn.text = '';
      this.startChunks(turn);
    } else if (event.kind === 'status') {
      turn.status = event.message;
      if (event.message.includes('备用') && !turn.notices.includes(event.message)) turn.notices.push(event.message);
    } else if (event.kind === 'sources') {
      turn.sources = event.sources;
    }
    this.changed();
  }

  stop() {
    const turn = this.turns.find(turn => turn.state === 'running');
    if (!turn) return;
    this.chunks?.close();
    this.chunks = undefined;
    turn.state = 'stopped';
    turn.status = '';
    this.changed();
  }

  fail(requestId: string, error: string) {
    const turn = this.turns.find(turn => turn.requestId === requestId && turn.state === 'running');
    if (!turn) return;
    this.chunks?.close();
    this.chunks = undefined;
    turn.state = 'failed';
    turn.status = '';
    turn.error = error;
    this.changed();
  }

  private startChunks(turn: ExplanationTurn) {
    this.chunks = createChunkBatcher(delta => {
      turn.text += delta;
      turn.status = '生成中…';
      this.changed();
    }, this.schedule);
  }
}
