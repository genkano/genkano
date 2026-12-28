/** Types JSON de `crates/model`. Les distances sont en centimètres. */

export type State =
	| {
			capability: 'power' | 'lock' | 'occupancy' | 'contact';
			value: boolean;
	  }
	| {
			capability:
				| 'brightness'
				| 'color_temperature'
				| 'cover_position'
				| 'target_temperature'
				| 'temperature'
				| 'humidity'
				| 'consumption'
				| 'battery';
			value: number;
	  };

export type Capability = State['capability'];

export interface Position {
	x: number;
	y: number;
}

export interface Rect extends Position {
	width: number;
	length: number;
}

export interface Room {
	id: string;
	name: string;
	area: Rect;
}

export interface Floor {
	id: string;
	name: string;
	width: number;
	length: number;
	rooms: Room[];
}

export interface Device {
	id: string;
	name: string;
	placement: { room: string; position: Position } | null;
	capabilities: Capability[];
}

export interface Snapshot {
	home: { floors: Floor[]; devices: Device[] };
	states: Record<string, State[]>;
}
