import { t } from './i18n';
import { said } from './i18n/phrases';
import { actionText, conditionText, deviceName, triggerText, type Names } from './automation';
import { describe } from './format';
import type { Action, Automation, Condition, Done, Trace, Verdict } from './model';

/** Une ligne d'explication, plus ou moins en retrait. */
export interface Line {
	depth: number;
	text: string;
	/** Vrai, faux, ou `null` si une valeur manquait. */
	held: boolean | null;
	/** La valeur trouvée, si elle explique le résultat. */
	found?: string;
}

/** Relie chaque résultat à sa phrase. Les deux suivent le même ordre. */
export function verdictLines(conditions: Condition[], verdicts: Verdict[], names: Names): Line[] {
	const lines: Line[] = [];
	const visit = (condition: Condition, depth: number) => {
		const verdict = verdicts[lines.length];
		if (!verdict) return;
		const { held, value } = verdict;
		const found = held !== true && value ? describe(value).replaceAll(' ', '\u00a0') : undefined;
		switch (condition.if) {
			case 'any':
			case 'all': {
				const text = condition.if === 'any' ? t('au moins une est vraie') : t('toutes sont vraies');
				lines.push({ depth, held, text });
				for (const part of condition.conditions) visit(part, depth + 1);
				return;
			}
			case 'not':
				lines.push({ depth, held, text: t('le contraire de') });
				visit(condition.condition, depth + 1);
				return;
			default:
				lines.push({ depth, held, found, text: conditionText(condition, names) });
		}
	};
	for (const condition of conditions) visit(condition, 0);
	return lines;
}

/** Les actions dans l'ordre où le serveur les compte : un « si », puis son contenu. */
export function numbered(actions: Action[]): Action[] {
	return actions.flatMap((action) =>
		action.do === 'if'
			? [action, ...numbered(action.then), ...numbered(action.else ?? [])]
			: [action]
	);
}

export interface StepLine {
	at_ms: number;
	text: string;
	lines: Line[];
	problems: string[];
}

export function stepLines(automation: Automation, steps: Done[], names: Names): StepLine[] {
	const actions = numbered(automation.actions);
	return steps.flatMap(({ action, at_ms, conditions = [], problems = [] }) => {
		const known = actions[action];
		if (!known) return [];
		const choice = known.do === 'if';
		return {
			at_ms,
			text: choice ? t('choisir la suite') : actionText(known, names),
			lines: choice ? verdictLines([known.condition], conditions, names) : [],
			problems: problems.map(({ device, reason }) =>
				device
					? t('{name} : {reason}', { name: deviceName(names.home, device), reason: said(reason) })
					: said(reason)
			)
		};
	});
}

/** Ce qui a lancé l'automatisation. */
export function cause({ triggers }: Automation, { trigger }: Trace, names: Names): string {
	if (trigger === null) return t('Reprise après un redémarrage');
	return triggers[trigger]
		? t('Quand {triggerText}', { triggerText: triggerText(triggers[trigger], names) })
		: t('Lancement');
}

export const OUTCOMES: Record<Trace['outcome'], string> = {
	blocked: t('Rien fait, une condition manquait'),
	busy: t('Rien fait, elle était déjà en cours'),
	too_often: t('Suspendue, elle se lançait sans arrêt'),
	queued: t('Attend son tour'),
	running: t('En cours'),
	finished: t('Terminée'),
	interrupted: t('Arrêtée avant la fin')
};

/** La suite donnée, avec les ordres restés sans effet. */
export function outcomeText({ outcome, steps }: Trace): string {
	const failed = steps.reduce((sum, { problems = [] }) => sum + problems.length, 0);
	if (failed === 0) return OUTCOMES[outcome];
	return `${OUTCOMES[outcome]}, ${failed} ${failed > 1 ? t('ordres sans effet') : t('ordre sans effet')}`;
}

/** Le résultat d'un essai, en une ligne. */
export function trialText({ outcome, steps }: Trace): string {
	if (outcome === 'blocked') return t('Il ne se passerait rien, une condition manque');
	const failed = steps.reduce((sum, { problems = [] }) => sum + problems.length, 0);
	if (failed === 0) return t('Tout se passerait bien');
	return t('{failed} {value} sans effet', {
		failed,
		value: failed > 1 ? t('ordres resteraient') : t('ordre resterait')
	});
}
