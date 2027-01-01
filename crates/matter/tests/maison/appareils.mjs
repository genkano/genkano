// Trois appareils Matter virtuels : une lampe, un pont avec cinq appareils, et un aspirateur.
//
// node --import ./ipv4.mjs appareils.mjs DOSSIER PORT
import { Environment, ServerNode } from '@matter/main';
import { BridgedDeviceBasicInformationServer } from '@matter/main/behaviors/bridged-device-basic-information';
import { ColorControlServer } from '@matter/main/behaviors/color-control';
import { DoorLockServer } from '@matter/main/behaviors/door-lock';
import { PowerSourceServer } from '@matter/main/behaviors/power-source';
import { RvcOperationalStateServer } from '@matter/main/behaviors/rvc-operational-state';
import { RvcRunModeServer } from '@matter/main/behaviors/rvc-run-mode';
import { SwitchServer } from '@matter/main/behaviors/switch';
import { ThermostatServer } from '@matter/main/behaviors/thermostat';
import { WindowCoveringServer } from '@matter/main/behaviors/window-covering';
import { ColorTemperatureLightDevice } from '@matter/main/devices/color-temperature-light';
import { ContactSensorDevice } from '@matter/main/devices/contact-sensor';
import { DoorLockDevice } from '@matter/main/devices/door-lock';
import { GenericSwitchDevice } from '@matter/main/devices/generic-switch';
import { HumiditySensorDevice } from '@matter/main/devices/humidity-sensor';
import { RoboticVacuumCleanerDevice } from '@matter/main/devices/robotic-vacuum-cleaner';
import { TemperatureSensorDevice } from '@matter/main/devices/temperature-sensor';
import { ThermostatDevice } from '@matter/main/devices/thermostat';
import { WindowCoveringDevice } from '@matter/main/devices/window-covering';
import { AggregatorEndpoint } from '@matter/main/endpoints/aggregator';
import { BridgedNodeEndpoint } from '@matter/main/endpoints/bridged-node';

const [folder, port] = process.argv.slice(2);
Environment.default.vars.set('storage.path', folder);

const appliance = (id, productName, offset, passcode, discriminator) =>
	ServerNode.create({
		id,
		network: { port: Number(port) + offset },
		commissioning: { passcode, discriminator },
		productDescription: { name: productName },
		basicInformation: {
			vendorName: 'Rusty',
			productName,
			serialNumber: `serie-${id}`,
			uniqueId: `unique-${id}`,
			hardwareVersion: 1,
			softwareVersion: 1
		}
	});

const lampNode = await appliance('lampe', 'Lampe', 0, 20202021, 3840);
await lampNode.add(
	ColorTemperatureLightDevice.with(ColorControlServer.with('ColorTemperature')),
	{
		id: 'lampe',
		onOff: { onOff: false },
		levelControl: { currentLevel: 127 },
		colorControl: {
			colorMode: 2,
			enhancedColorMode: 2,
			colorTemperatureMireds: 300,
			colorTempPhysicalMinMireds: 153,
			colorTempPhysicalMaxMireds: 454,
			coupleColorTempToLevelMinMireds: 153,
			startUpColorTemperatureMireds: null
		}
	}
);

const bridge = await appliance('pont', 'Pont', 1, 20202022, 1025);
const aggregator = await bridge.add(AggregatorEndpoint, { id: 'pont' });
const label = (nodeLabel) => ({
	bridgedDeviceBasicInformation: {
		nodeLabel,
		productName: 'Virtuel',
		reachable: true,
		uniqueId: nodeLabel
	}
});
const Bridged = BridgedDeviceBasicInformationServer;

await aggregator.add(ThermostatDevice.with(Bridged, ThermostatServer.with('Heating')), {
	id: 'radiateur',
	...label('Radiateur'),
	thermostat: {
		localTemperature: 1950,
		occupiedHeatingSetpoint: 2000,
		minHeatSetpointLimit: 500,
		maxHeatSetpointLimit: 3000,
		absMinHeatSetpointLimit: 500,
		absMaxHeatSetpointLimit: 3000,
		controlSequenceOfOperation: 2,
		systemMode: 4
	}
});
await aggregator.add(
	WindowCoveringDevice.with(Bridged, WindowCoveringServer.with('Lift', 'PositionAwareLift')),
	{
		id: 'volet',
		...label('Volet'),
		windowCovering: {
			configStatus: { operational: true, liftPositionAware: true },
			currentPositionLiftPercent100ths: 3000,
			targetPositionLiftPercent100ths: 3000
		}
	}
);
await aggregator.add(DoorLockDevice.with(Bridged, DoorLockServer), {
	id: 'serrure',
	...label('Serrure'),
	doorLock: {
		lockState: 1,
		lockType: 0,
		actuatorEnabled: true,
		operatingMode: 0,
		// Les bits sont inversés dans Matter : `false` veut dire permis.
		supportedOperatingModes: {
			normal: false,
			vacation: true,
			privacy: true,
			noRemoteLockUnlock: false,
			passage: true,
			alwaysSet: 2047
		}
	}
});

// Un capteur à pile et un bouton double : plusieurs points d'accès, un seul boîtier.
const Box = BridgedNodeEndpoint.with(Bridged, PowerSourceServer.with('Battery'));
const box = await aggregator.add(Box, {
	id: 'capteur',
	...label('Capteur'),
	powerSource: {
		status: 1,
		order: 0,
		description: 'Pile',
		batPercentRemaining: 160,
		batChargeLevel: 0,
		batReplacementNeeded: false,
		batReplaceability: 1
	}
});
const thermometer = await box.add(TemperatureSensorDevice, {
	id: 'temperature',
	temperatureMeasurement: { measuredValue: 2150 }
});
await box.add(HumiditySensorDevice, {
	id: 'humidite',
	relativeHumidityMeasurement: { measuredValue: 4800 }
});
await box.add(ContactSensorDevice, { id: 'contact', booleanState: { stateValue: true } });

const remote = await aggregator.add(BridgedNodeEndpoint.with(Bridged), {
	id: 'telecommande',
	...label('Télécommande')
});
const Button = GenericSwitchDevice.with(
	SwitchServer.with(
		'MomentarySwitch',
		'MomentarySwitchRelease',
		'MomentarySwitchLongPress',
		'MomentarySwitchMultiPress'
	)
);
const buttons = [];
for (const id of ['haut', 'bas']) {
	const settings = { numberOfPositions: 2, currentPosition: 0, multiPressMax: 2 };
	buttons.push(await remote.add(Button, { id, switch: settings }));
}

// Un aspirateur sur sa base. Comme un vrai, il dit « pas maintenant » à une pause inutile.
const STOPPED = 0;
const RUNNING = 1;
const PAUSED = 2;
const ERROR = 3;
const SEEKING_CHARGER = 64;
const DOCKED = 66;
const IDLE_MODE = 1;
const CLEANING_MODE = 2;
const answer = (errorStateId) => ({ commandResponseState: { errorStateId } });
class RunMode extends RvcRunModeServer {
	async changeToMode(request) {
		const result = await super.changeToMode(request);
		if (result.status === 0) {
			const moving = request.newMode === CLEANING_MODE;
			this.agent.get(RvcOperationalStateServer).state.operationalState = moving ? RUNNING : STOPPED;
		}
		return result;
	}
}
class Operation extends RvcOperationalStateServer {
	pause() {
		if (this.state.operationalState !== RUNNING) return answer(3);
		this.state.operationalState = PAUSED;
		return answer(0);
	}
	resume() {
		if (this.state.operationalState !== PAUSED) return answer(3);
		this.state.operationalState = RUNNING;
		return answer(0);
	}
	goHome() {
		this.state.operationalState = SEEKING_CHARGER;
		this.agent.get(RvcRunModeServer).state.currentMode = IDLE_MODE;
		return answer(0);
	}
}
const vacuumNode = await appliance('aspirateur', 'Aspirateur', 2, 20202023, 2560);
const vacuum = await vacuumNode.add(
	RoboticVacuumCleanerDevice.with(RunMode, Operation, PowerSourceServer.with('Battery')),
	{
		id: 'aspirateur',
		rvcRunMode: {
			supportedModes: [
				{ label: 'Repos', mode: IDLE_MODE, modeTags: [{ value: 16384 }] },
				{ label: 'Ménage', mode: CLEANING_MODE, modeTags: [{ value: 16385 }] }
			],
			currentMode: IDLE_MODE
		},
		rvcOperationalState: {
			phaseList: null,
			currentPhase: null,
			operationalStateList: [STOPPED, RUNNING, PAUSED, ERROR, SEEKING_CHARGER, DOCKED].map(
				(operationalStateId) => ({ operationalStateId })
			),
			operationalState: DOCKED,
			operationalError: { errorStateId: 0 }
		},
		powerSource: {
			status: 1,
			order: 0,
			description: 'Batterie',
			batPercentRemaining: 190,
			batChargeLevel: 0,
			batReplacementNeeded: false,
			batReplaceability: 1
		}
	}
);

const nodes = [lampNode, bridge, vacuumNode];
await Promise.all(nodes.map((node) => node.start()));
for (const node of nodes) {
	console.log(`code ${node.state.commissioning.pairingCodes.manualPairingCode}`);
}
console.log('prêts');

// Chaque ligne reçue agit sur les appareils, comme une personne dans la maison.
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
process.stdin.setEncoding('utf8');
process.stdin.on('data', async (text) => {
	for (const line of text.split('\n').filter(Boolean)) {
		const [action, value] = line.split(' ');
		if (action === 'temperature') {
			await thermometer.set({ temperatureMeasurement: { measuredValue: Number(value) } });
		} else if (action === 'appui') {
			const button = buttons[Number(value) - 1];
			await button.set({ switch: { rawPosition: 1 } });
			await wait(100);
			await button.set({ switch: { rawPosition: 0 } });
		} else if (action === 'aspirateur') {
			await vacuum.set({ rvcOperationalState: { operationalState: Number(value) } });
		} else if (action === 'arret') {
			await lampNode.cancel();
		}
	}
});
process.stdin.on('end', () => process.exit());
