import { expect, it } from 'vitest';
import { newAutomation } from './automation';
import demo from './demo/home.json';
import type { Action, Automation, Snapshot, Trace } from './model';
import { cause, numbered, outcomeText, stepLines, trialText, verdictLines } from './trace';

const names = { home: (demo as unknown as Snapshot).home, scenes: [] };
const lamp = (value: boolean): Action => ({
	do: 'command',
	device: 'entree.plafonnier',
	command: 'set_power',
	value
});
const night = { if: 'sun', up: false } as const;
const automation: Automation = {
	...newAutomation(),
	triggers: [{ on: 'time', at: '07:00' }],
	actions: [
		{
			do: 'if',
			condition: night,
			then: [lamp(true), { do: 'wait', seconds: 5 }],
			else: [lamp(false)]
		},
		lamp(false)
	]
};
const trace: Trace = {
	id: 1,
	at_ms: 0,
	trigger: 0,
	conditions: [],
	outcome: 'finished',
	steps: [
		{ action: 0, at_ms: 1, conditions: [{ held: false }] },
		{ action: 3, at_ms: 2 },
		{ action: 4, at_ms: 3, problems: [{ device: 'entree.plafonnier', reason: 'pas de réponse' }] }
	]
};

it('les actions se comptent comme sur le serveur', () => {
	expect(numbered(automation.actions).map((action) => action.do)).toEqual([
		'if',
		'command',
		'wait',
		'command',
		'command'
	]);
});

it('chaque action faite retrouve sa phrase et ses problèmes', () => {
	const steps = stepLines(automation, trace.steps, names);
	expect(steps.map(({ text }) => text)).toEqual([
		'choisir la suite',
		'éteindre Plafonnier (Entrée)',
		'éteindre Plafonnier (Entrée)'
	]);
	expect(steps[0].lines).toEqual([{ depth: 0, held: false, text: 'il fait nuit' }]);
	expect(steps[2].problems).toEqual(['Plafonnier (Entrée) : pas de réponse']);
	expect(outcomeText(trace)).toBe('Terminée, 1 ordre sans effet');
});

it('une condition fausse montre la valeur trouvée', () => {
	const cold = {
		if: 'state',
		device: 'entree.climat',
		test: { comparison: 'below', capability: 'temperature', value: 180 }
	} as const;
	const lines = verdictLines(
		[
			{ if: 'any', conditions: [night, cold] },
			{ if: 'not', condition: night }
		],
		[
			{ held: false },
			{ held: false },
			{ held: false, value: { capability: 'temperature', value: 214 } },
			{ held: null },
			{ held: null }
		],
		names
	);
	expect(lines.map(({ depth, held }) => [depth, held])).toEqual([
		[0, false],
		[1, false],
		[1, false],
		[0, null],
		[1, null]
	]);
	expect(lines[2].found).toBe('21,4\u00a0°C');
});

it('la cause est le déclencheur, ou un redémarrage', () => {
	expect(cause(automation, trace, names)).toBe('Quand il est 07:00');
	expect(cause(automation, { ...trace, trigger: null }, names)).toContain('redémarrage');
});

it('un essai dit ce qui se passerait', () => {
	expect(trialText(trace)).toBe('1 ordre resterait sans effet');
	expect(trialText({ ...trace, steps: [] })).toBe('Tout se passerait bien');
	expect(trialText({ ...trace, outcome: 'blocked', steps: [] })).toContain('rien');
});
