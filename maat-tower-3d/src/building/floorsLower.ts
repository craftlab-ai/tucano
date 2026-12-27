import * as THREE from 'three';
import { createWeightBadgeTexture } from '../textures';
import { ATRIUM_CENTER, FLOORS_META, FloorInstance, Interactable } from '../types';
import {
  FloorBuildContext,
  addFloorAmbientLights,
  animateRelic,
  createFeatherRelic,
  createInteractivePedestal,
} from './floorsCommon';

export function buildLowerFloors(ctx: FloorBuildContext): FloorInstance[] {
  return [
    buildFloor1Atrium(ctx),
    buildFloor2MaatGallery(ctx),
    buildFloor3WeightsArchive(ctx),
    buildFloor4HangingGarden(ctx),
    buildFloor5GearChamber(ctx),
  ];
}

// ============================================================================
// ANDAR 01 — ÁTRIO DA SOLEIRA (Espelho d'água + Relógio Solar)
// ============================================================================
function buildFloor1Atrium(ctx: FloorBuildContext): FloorInstance {
  const meta = FLOORS_META[0];
  const root = new THREE.Group();
  root.position.set(0, meta.footprint.y, 0);

  const brassMat = new THREE.MeshStandardMaterial({
    map: ctx.textures.brushedBrass,
    roughness: 0.25,
    metalness: 0.88,
  });
  const ceramicMat = new THREE.MeshStandardMaterial({
    map: ctx.textures.maatCeramic,
    bumpMap: ctx.textures.maatCeramicBump,
    bumpScale: 0.07,
    roughness: 0.26,
  });
  const travMat = new THREE.MeshStandardMaterial({
    map: ctx.textures.travertine,
    roughness: 0.7,
  });

  // Espelho d'água circular monumental sob o Pêndulo de Maat
  const poolRim = new THREE.Mesh(new THREE.TorusGeometry(3.55, 0.24, 12, 40), travMat);
  poolRim.rotation.x = Math.PI / 2;
  poolRim.position.set(ATRIUM_CENTER.x, 0.24, ATRIUM_CENTER.z);
  root.add(poolRim);

  const poolWaterMat = new THREE.MeshStandardMaterial({
    color: 0x16425b,
    bumpMap: ctx.textures.waterBump,
    bumpScale: 0.1,
    roughness: 0.1,
    metalness: 0.72,
    emissive: 0x0b2533,
    emissiveIntensity: 0.4,
  });
  const poolWater = new THREE.Mesh(new THREE.CircleGeometry(3.45, 36), poolWaterMat);
  poolWater.rotation.x = -Math.PI / 2;
  poolWater.position.set(ATRIUM_CENTER.x, 0.14, ATRIUM_CENTER.z);
  root.add(poolWater);

  // Faixa dourada do Meridiano Solar apontando para +Z (sul da entrada)
  const meridianMat = new THREE.MeshStandardMaterial({
    color: 0xffd166,
    emissive: 0xd99b26,
    emissiveIntensity: 0.9,
  });
  const meridianInlay = new THREE.Mesh(new THREE.BoxGeometry(0.24, 0.05, 6.4), meridianMat);
  meridianInlay.position.set(0, 0.03, 4.6);
  root.add(meridianInlay);

  // Ponteiro monumental do Relógio Solar sobre a piscina
  const gnomonPivot = new THREE.Group();
  gnomonPivot.position.set(ATRIUM_CENTER.x, 0.35, ATRIUM_CENTER.z);
  const gnomonArm = new THREE.Mesh(new THREE.BoxGeometry(0.26, 0.22, 3.25), brassMat);
  gnomonArm.position.z = 1.55;
  gnomonPivot.add(gnomonArm);

  const sunBeamMat = new THREE.MeshBasicMaterial({
    color: 0xffd26a,
    transparent: true,
    opacity: 0.48,
    blending: THREE.AdditiveBlending,
  });
  const sunBeam = new THREE.Mesh(new THREE.BoxGeometry(0.18, 0.12, 4.6), sunBeamMat);
  sunBeam.position.set(0, 0.12, 2.5);
  gnomonPivot.add(sunBeam);
  root.add(gnomonPivot);

  // Balcão ondulado de recepção estilo MAAT na ala leste
  for (let i = 0; i < 6; i++) {
    const seg = new THREE.Mesh(new THREE.BoxGeometry(0.95, 1.15, 1.25), ceramicMat);
    seg.position.set(5.4 + i * 0.85, 0.575, 2.2 + Math.sin(i * 0.65) * 1.15);
    seg.rotation.y = -Math.cos(i * 0.65) * 0.32;
    seg.castShadow = true;
    root.add(seg);
  }
  // Bancos de travertino na ala oeste
  for (const bz of [1.8, 5.4]) {
    const bench = new THREE.Mesh(new THREE.BoxGeometry(3.8, 0.52, 1.05), travMat);
    bench.position.set(-7.6, 0.26, bz);
    bench.castShadow = true;
    root.add(bench);
  }

  // Pedestal interativo do Relógio Solar
  const dialPed = createInteractivePedestal(0, 2.65, 0xe8b954);
  const wheel = new THREE.Mesh(new THREE.TorusGeometry(0.35, 0.055, 10, 20), brassMat);
  wheel.position.y = 1.42;
  wheel.rotation.x = Math.PI * 0.3;
  dialPed.group.add(wheel);
  root.add(dialPed.group);

  let step = 3; // 0..7, alvo = 0 (apontando para +Z, alinhado ao meridiano!)
  let currentAngle = (step * Math.PI) / 4;
  let solved = false;

  const interactables: Interactable[] = [
    {
      id: 'f1-sundial',
      floor: 1,
      mesh: dialPed.group,
      position: new THREE.Vector3(0, meta.footprint.y + 1.1, 2.65),
      radius: 2.8,
      getLabel: () => (solved ? 'Relógio Solar Alinhado' : 'Girar Relógio Solar (+45°)'),
      isAvailable: () => !solved,
      onInteract: () => {
        if (solved) return;
        step = (step + 1) % 8;
        ctx.audio.playMechanismClick();
        if (step === 0) {
          solved = true;
          dialPed.ringMat.color.setHex(0x63e6be);
          dialPed.ringMat.emissive.setHex(0x38d9a9);
          poolWaterMat.emissive.setHex(0x523f12);
          poolWaterMat.emissiveIntensity = 0.7;
          ctx.onFloorSolved(1);
        } else {
          const deg = (8 - step) * 45;
          ctx.onToast(`Relógio Solar rotacionado — faltam ${deg}° para o Meridiano de Maat.`, 'info');
        }
      },
    },
  ];

  const relicPos = new THREE.Vector3(9.8, 1.4, 6.8);
  const relicMesh = createFeatherRelic(relicPos);
  root.add(relicMesh);

  const floorLights = addFloorAmbientLights(root, meta.footprint.ambientHex, 0, 0, meta.footprint.height);

  const instance: FloorInstance = {
    meta,
    root,
    frontFacade: new THREE.Group(),
    interactables,
    obstacles: [
      { minX: -3.5, maxX: 3.5, minZ: -5.5, maxZ: 1.4 }, // Piscina central
      { minX: 4.8, maxX: 10.6, minZ: 0.7, maxZ: 3.9 }, // Recepção
    ],
    relicMesh,
    relicPos,
    relicCollected: false,
    isSolved: () => solved,
    getProgressText: () => (solved ? 'Meridiano Solar calibrado (0°)' : `Desvio atual: ${((8 - step) % 8) * 45}°`),
    floorLights,
    update(dt, elapsed) {
      const targetAngle = (step * Math.PI) / 4;
      // Interpolação angular suave pelo caminho mais curto
      let diff = targetAngle - currentAngle;
      while (diff > Math.PI) diff -= Math.PI * 2;
      while (diff < -Math.PI) diff += Math.PI * 2;
      currentAngle += diff * Math.min(1, dt * 7);
      gnomonPivot.rotation.y = currentAngle;
      wheel.rotation.z = -currentAngle * 2;
      sunBeamMat.opacity = solved ? 0.85 : 0.42 + Math.sin(elapsed * 3) * 0.1;
      animateRelic(instance, elapsed);
    },
  };
  return instance;
}

// ============================================================================
// ANDAR 02 — GALERIA MAAT (3 Esculturas Cinéticas + Paredes Curvas de Azulejo)
// ============================================================================
function buildFloor2MaatGallery(ctx: FloorBuildContext): FloorInstance {
  const meta = FLOORS_META[1];
  const root = new THREE.Group();
  root.position.set(0, meta.footprint.y, 0);

  const ceramicMat = new THREE.MeshStandardMaterial({
    map: ctx.textures.maatCeramic,
    bumpMap: ctx.textures.maatCeramicBump,
    bumpScale: 0.08,
    roughness: 0.25,
  });
  const brassMat = new THREE.MeshStandardMaterial({
    map: ctx.textures.brushedBrass,
    roughness: 0.24,
    metalness: 0.86,
  });

  // Paredes expositivas curvas em cerâmica branca
  for (const side of [-1, 1]) {
    const wall = new THREE.Mesh(new THREE.BoxGeometry(0.42, 3.6, 7.2), ceramicMat);
    wall.position.set(-1.4 + side * 9.2, 1.8, 2.2);
    wall.rotation.y = side * 0.16;
    wall.castShadow = true;
    root.add(wall);
  }

  // Três esculturas cinéticas em plintos — todas precisam apontar para o centro (0, -2.0)
  const specs = [
    { x: -7.2, z: 4.0, initStep: 2, targetStep: 0 },
    { x: -1.4, z: 6.2, initStep: 1, targetStep: 0 },
    { x: 4.8, z: 4.0, initStep: 3, targetStep: 0 },
  ];

  const states = specs.map((s) => ({
    step: s.initStep,
    currentRot: 0,
    targetAngle: Math.atan2(ATRIUM_CENTER.x - s.x, ATRIUM_CENTER.z - s.z),
    rotor: new THREE.Group(),
    ringMat: null as unknown as THREE.MeshStandardMaterial,
    beamMat: null as unknown as THREE.MeshBasicMaterial,
  }));

  const interactables: Interactable[] = [];
  let solved = false;

  specs.forEach((sp, idx) => {
    const ped = createInteractivePedestal(sp.x, sp.z, 0xe8e0d0);
    root.add(ped.group);

    // Marcador dourado no chão indicando a direção alvo (para o átrio central)
    const st = states[idx];
    const chevron = new THREE.Mesh(new THREE.ConeGeometry(0.22, 0.55, 4), brassMat);
    chevron.rotation.x = Math.PI / 2;
    const dirX = Math.sin(st.targetAngle);
    const dirZ = Math.cos(st.targetAngle);
    chevron.position.set(sp.x + dirX * 1.25, 0.08, sp.z + dirZ * 1.25);
    chevron.rotation.z = -st.targetAngle;
    root.add(chevron);

    // Escultura cinética giratória (arco cerâmico + seta dourada)
    st.rotor.position.set(sp.x, 1.25, sp.z);
    const arc = new THREE.Mesh(new THREE.TorusGeometry(0.68, 0.13, 10, 24, Math.PI * 1.35), ceramicMat);
    arc.position.y = 0.72;
    st.rotor.add(arc);

    const pointer = new THREE.Mesh(new THREE.ConeGeometry(0.18, 0.95, 6), brassMat);
    pointer.rotation.x = Math.PI / 2;
    pointer.position.set(0, 0.72, 0.65);
    st.rotor.add(pointer);

    const beamMat = new THREE.MeshBasicMaterial({
      color: 0xffde85,
      transparent: true,
      opacity: 0.14,
      blending: THREE.AdditiveBlending,
    });
    const coneLight = new THREE.Mesh(new THREE.CylinderGeometry(0.15, 0.85, 3.6, 16, 1, true), beamMat);
    coneLight.position.y = 1.85;
    st.rotor.add(coneLight);

    st.currentRot = st.targetAngle + (st.step * Math.PI) / 2;
    st.rotor.rotation.y = st.currentRot;
    st.ringMat = ped.ringMat;
    st.beamMat = beamMat;
    root.add(st.rotor);

    interactables.push({
      id: `f2-sculpt-${idx}`,
      floor: 2,
      mesh: ped.group,
      position: new THREE.Vector3(sp.x, meta.footprint.y + 1.2, sp.z),
      radius: 2.5,
      getLabel: () =>
        st.step === 0 ? `Escultura ${idx + 1} Alinhada` : `Girar Escultura Cinética ${idx + 1}`,
      isAvailable: () => !solved,
      onInteract: () => {
        if (solved) return;
        st.step = (st.step + 1) % 4;
        ctx.audio.playMechanismClick();
        const aligned = st.step === 0;
        st.ringMat.color.setHex(aligned ? 0x63e6be : 0xe8e0d0);
        st.ringMat.emissive.setHex(aligned ? 0x38d9a9 : 0xcfb990);
        st.beamMat.opacity = aligned ? 0.36 : 0.12;

        if (states.every((s) => s.step === 0)) {
          solved = true;
          ctx.onFloorSolved(2);
        } else if (aligned) {
          ctx.onToast(`Escultura ${idx + 1} alinhada ao Eixo de Maat!`, 'gold');
        }
      },
    });
  });

  const relicPos = new THREE.Vector3(-11.2, 1.35, -4.5);
  const relicMesh = createFeatherRelic(relicPos);
  root.add(relicMesh);

  const floorLights = addFloorAmbientLights(root, meta.footprint.ambientHex, -1.4, 0.4, meta.footprint.height);

  const instance: FloorInstance = {
    meta,
    root,
    frontFacade: new THREE.Group(),
    interactables,
    obstacles: [
      { minX: -11.0, maxX: -10.1, minZ: -1.5, maxZ: 6.0 },
      { minX: 7.3, maxX: 8.3, minZ: -1.5, maxZ: 6.0 },
    ],
    relicMesh,
    relicPos,
    relicCollected: false,
    isSolved: () => solved,
    getProgressText: () => {
      const done = states.filter((s) => s.step === 0).length;
      return `${done} / 3 esculturas apontando para o eixo`;
    },
    floorLights,
    update(dt, elapsed) {
      states.forEach((st) => {
        const want = st.targetAngle + (st.step * Math.PI) / 2;
        let diff = want - st.currentRot;
        while (diff > Math.PI) diff -= Math.PI * 2;
        while (diff < -Math.PI) diff += Math.PI * 2;
        st.currentRot += diff * Math.min(1, dt * 7);
        st.rotor.rotation.y = st.currentRot;
      });
      animateRelic(instance, elapsed);
    },
  };
  return instance;
}

// ============================================================================
// ANDAR 03 — ARQUIVO DOS PESOS (Balança Monumental de Maat — 7 kg vs 7 kg)
// ============================================================================
function buildFloor3WeightsArchive(ctx: FloorBuildContext): FloorInstance {
  const meta = FLOORS_META[2];
  const root = new THREE.Group();
  root.position.set(0, meta.footprint.y, 0);

  const brassMat = new THREE.MeshStandardMaterial({
    map: ctx.textures.brushedBrass,
    roughness: 0.26,
    metalness: 0.88,
  });
  const shelfMat = new THREE.MeshStandardMaterial({ color: 0x1e2029, roughness: 0.6, metalness: 0.4 });
  const spineMat = new THREE.MeshStandardMaterial({
    color: 0xd99e43,
    emissive: 0x8f5d14,
    emissiveIntensity: 0.45,
  });

  // Estantes monumentais do arquivo nas laterais
  for (const sx of [-8.2, 10.6]) {
    for (const sz of [-3.2, 1.4, 5.6]) {
      const shelf = new THREE.Mesh(new THREE.BoxGeometry(1.1, 3.9, 3.0), shelfMat);
      shelf.position.set(sx, 1.95, sz);
      shelf.castShadow = true;
      root.add(shelf);

      for (let r = 0; r < 3; r++) {
        const ledger = new THREE.Mesh(new THREE.BoxGeometry(1.16, 0.24, 2.5), spineMat);
        ledger.position.set(sx, 0.9 + r * 1.05, sz);
        root.add(ledger);
      }
    }
  }

  // Balança de Maat em 3D real no centro da sala (1.2, 3.2)
  const scaleRoot = new THREE.Group();
  scaleRoot.position.set(1.2, 0, 3.2);
  const stand = new THREE.Mesh(new THREE.CylinderGeometry(0.24, 0.42, 3.6, 12), brassMat);
  stand.position.y = 1.8;
  scaleRoot.add(stand);

  const beamPivot = new THREE.Group();
  beamPivot.position.y = 3.45;
  const beam = new THREE.Mesh(new THREE.BoxGeometry(5.2, 0.16, 0.22), brassMat);
  beamPivot.add(beam);

  // Prato esquerdo (fixo: 7 kg)
  const leftPanGroup = new THREE.Group();
  leftPanGroup.position.set(-2.35, -1.55, 0);
  const leftChain = new THREE.Mesh(new THREE.CylinderGeometry(0.03, 0.03, 1.55, 8), brassMat);
  leftChain.position.y = 0.78;
  leftPanGroup.add(leftChain);
  const leftDish = new THREE.Mesh(new THREE.CylinderGeometry(0.92, 0.72, 0.18, 20), brassMat);
  leftPanGroup.add(leftDish);
  const heartStone = new THREE.Mesh(
    new THREE.DodecahedronGeometry(0.48, 0),
    new THREE.MeshStandardMaterial({ color: 0x3b242a, emissive: 0x6b222c, emissiveIntensity: 0.45, roughness: 0.3 })
  );
  heartStone.position.y = 0.46;
  leftPanGroup.add(heartStone);

  const leftBadge = new THREE.Mesh(
    new THREE.PlaneGeometry(1.25, 0.62),
    new THREE.MeshBasicMaterial({ map: createWeightBadgeTexture('7 kg', '#f08a6c') })
  );
  leftBadge.position.set(0, 1.35, 0.25);
  leftPanGroup.add(leftBadge);
  beamPivot.add(leftPanGroup);

  // Prato direito (começa com base 2 kg; jogador adiciona +3, +2, +1)
  const rightPanGroup = new THREE.Group();
  rightPanGroup.position.set(2.35, -1.55, 0);
  const rightChain = new THREE.Mesh(new THREE.CylinderGeometry(0.03, 0.03, 1.55, 8), brassMat);
  rightChain.position.y = 0.78;
  rightPanGroup.add(rightChain);
  const rightDish = new THREE.Mesh(new THREE.CylinderGeometry(0.92, 0.72, 0.18, 20), brassMat);
  rightPanGroup.add(rightDish);

  const baseBlock = new THREE.Mesh(new THREE.BoxGeometry(0.45, 0.32, 0.45), brassMat);
  baseBlock.position.set(-0.22, 0.24, 0);
  rightPanGroup.add(baseBlock);

  const rightBadgeMat = new THREE.MeshBasicMaterial({ map: createWeightBadgeTexture('2 kg', '#e8c166') });
  const rightBadge = new THREE.Mesh(new THREE.PlaneGeometry(1.25, 0.62), rightBadgeMat);
  rightBadge.position.set(0, 1.35, 0.25);
  rightPanGroup.add(rightBadge);
  beamPivot.add(rightPanGroup);

  scaleRoot.add(beamPivot);
  root.add(scaleRoot);

  // 3 Pedestais de contrapeso (+3 kg, +2 kg, +1 kg)
  const weights = [
    { label: '3 kg', mass: 3, x: -4.2, z: 6.4, active: false, panPos: new THREE.Vector3(0.28, 0.34, 0) },
    { label: '2 kg', mass: 2, x: 1.2, z: 7.4, active: false, panPos: new THREE.Vector3(0, 0.65, 0.12) },
    { label: '1 kg', mass: 1, x: 6.4, z: 6.4, active: false, panPos: new THREE.Vector3(-0.18, 0.56, -0.18) },
  ];

  let solved = false;
  let currentTilt = 0.28;
  const interactables: Interactable[] = [];

  const getRightWeight = () => 2 + weights.reduce((acc, w) => acc + (w.active ? w.mass : 0), 0);

  const refreshBadge = () => {
    const rw = getRightWeight();
    const color = rw === 7 ? '#63e6be' : rw > 7 ? '#f2785c' : '#e8c166';
    if (rightBadgeMat.map) rightBadgeMat.map.dispose();
    rightBadgeMat.map = createWeightBadgeTexture(`${rw} kg`, color);
    rightBadgeMat.needsUpdate = true;
  };

  weights.forEach((w, idx) => {
    const ped = createInteractivePedestal(w.x, w.z, 0xd99e43);
    root.add(ped.group);

    // Bloco visível no pedestal quando NÃO está no prato
    const size = 0.26 + w.mass * 0.08;
    const pedBlock = new THREE.Mesh(new THREE.BoxGeometry(size, size, size), brassMat);
    pedBlock.position.set(0, 1.25 + size / 2, 0);
    ped.group.add(pedBlock);

    // Bloco espelho no prato direito quando ATIVO
    const panBlock = new THREE.Mesh(new THREE.BoxGeometry(size, size, size), brassMat);
    panBlock.position.copy(w.panPos);
    panBlock.visible = false;
    rightPanGroup.add(panBlock);

    interactables.push({
      id: `f3-weight-${idx}`,
      floor: 3,
      mesh: ped.group,
      position: new THREE.Vector3(w.x, meta.footprint.y + 1.2, w.z),
      radius: 2.4,
      getLabel: () =>
        w.active ? `Remover contrapeso de ${w.label} da balança` : `Colocar contrapeso de ${w.label} na balança`,
      isAvailable: () => !solved,
      onInteract: () => {
        if (solved) return;
        w.active = !w.active;
        pedBlock.visible = !w.active;
        panBlock.visible = w.active;
        ped.ringMat.color.setHex(w.active ? 0x63e6be : 0xd99e43);
        ped.ringMat.emissive.setHex(w.active ? 0x38d9a9 : 0xd99e43);
        ctx.audio.playMechanismClick();
        refreshBadge();

        const rw = getRightWeight();
        if (rw === 7) {
          solved = true;
          ctx.onFloorSolved(3);
        } else if (rw > 7) {
          ctx.onToast(`Peso excedeu (${rw} kg vs 7 kg). Remova um contrapeso.`, 'warn');
        } else {
          ctx.onToast(`Prato direito em ${rw} kg — objetivo: 7 kg.`, 'info');
        }
      },
    });
  });

  const relicPos = new THREE.Vector3(8.5, 1.35, -3.2);
  const relicMesh = createFeatherRelic(relicPos);
  root.add(relicMesh);

  const floorLights = addFloorAmbientLights(root, meta.footprint.ambientHex, 1.2, -0.3, meta.footprint.height);

  const instance: FloorInstance = {
    meta,
    root,
    frontFacade: new THREE.Group(),
    interactables,
    obstacles: [
      { minX: -9.1, maxX: -7.2, minZ: -5.0, maxZ: 7.5 },
      { minX: 9.7, maxX: 11.6, minZ: -5.0, maxZ: 7.5 },
      { minX: -1.4, maxX: 3.8, minZ: 2.2, maxZ: 4.2 },
    ],
    relicMesh,
    relicPos,
    relicCollected: false,
    isSolved: () => solved,
    getProgressText: () => `Balança: 7 kg (Esq) vs ${getRightWeight()} kg (Dir)`,
    floorLights,
    update(dt, elapsed) {
      const rw = getRightWeight();
      // Se rw < 7, lado esquerdo pesa mais (inclinação positiva em Z); se rw === 7 -> 0!
      const targetTilt = THREE.MathUtils.clamp((7 - rw) * 0.08, -0.32, 0.32);
      currentTilt = THREE.MathUtils.lerp(currentTilt, targetTilt, Math.min(1, dt * 5));
      beamPivot.rotation.z = currentTilt + Math.sin(elapsed * 1.8) * (solved ? 0.005 : 0.015);
      // Mantém os pratos pendurados na vertical
      leftPanGroup.rotation.z = -beamPivot.rotation.z;
      rightPanGroup.rotation.z = -beamPivot.rotation.z;
      animateRelic(instance, elapsed);
    },
  };
  return instance;
}

// ============================================================================
// ANDAR 04 — JARDIM SUSPENSO (Terraço em balanço, Papiro & 3 Comportas)
// ============================================================================
function buildFloor4HangingGarden(ctx: FloorBuildContext): FloorInstance {
  const meta = FLOORS_META[3];
  const root = new THREE.Group();
  root.position.set(0, meta.footprint.y, 0);

  const concreteMat = new THREE.MeshStandardMaterial({ map: ctx.textures.ribbedConcrete, roughness: 0.8 });
  const reedMat = new THREE.MeshStandardMaterial({ color: 0x3b8c66, roughness: 0.65 });
  const goldLeafMat = new THREE.MeshStandardMaterial({ color: 0xc2b053, roughness: 0.55 });
  const brassMat = new THREE.MeshStandardMaterial({ map: ctx.textures.brushedBrass, roughness: 0.28, metalness: 0.85 });

  // Fonte central de Lótus em latão (3.2, 4.6)
  const fountainBase = new THREE.Mesh(new THREE.CylinderGeometry(2.2, 2.5, 0.65, 24), concreteMat);
  fountainBase.position.set(3.2, 0.32, 4.6);
  root.add(fountainBase);

  const fountainWaterMat = new THREE.MeshStandardMaterial({
    color: 0x26797a,
    emissive: 0x0e3b3c,
    emissiveIntensity: 0.35,
    roughness: 0.14,
    metalness: 0.65,
  });
  const fountainWater = new THREE.Mesh(new THREE.CircleGeometry(1.98, 24), fountainWaterMat);
  fountainWater.rotation.x = -Math.PI / 2;
  fountainWater.position.set(3.2, 0.66, 4.6);
  root.add(fountainWater);

  const fountainJet = new THREE.Mesh(
    new THREE.ConeGeometry(0.48, 2.2, 12),
    new THREE.MeshBasicMaterial({ color: 0x86f5e6, transparent: true, opacity: 0.0 })
  );
  fountainJet.position.set(3.2, 1.75, 4.6);
  root.add(fountainJet);

  // Vegetação procedural (Jardineiras de papiro e oliveiras douradas)
  const reeds: THREE.Object3D[] = [];
  const planterCoords: [number, number][] = [
    [-8.8, 7.6],
    [-2.0, 9.8],
    [8.2, 9.8],
    [13.4, 5.2],
    [13.4, -2.5],
    [13.4, -7.2],
  ];
  for (const [px, pz] of planterCoords) {
    const box = new THREE.Mesh(new THREE.BoxGeometry(2.6, 0.72, 2.2), concreteMat);
    box.position.set(px, 0.36, pz);
    box.castShadow = true;
    root.add(box);

    for (let k = 0; k < 7; k++) {
      const stalk = new THREE.Group();
      const ox = (Math.sin(k * 2.1) * 0.75);
      const oz = (Math.cos(k * 1.7) * 0.6);
      const h = 1.65 + (k % 3) * 0.45;
      stalk.position.set(px + ox, 0.72, pz + oz);

      const stem = new THREE.Mesh(new THREE.CylinderGeometry(0.035, 0.055, h, 6), reedMat);
      stem.position.y = h / 2;
      stalk.add(stem);

      const tuft = new THREE.Mesh(new THREE.DodecahedronGeometry(0.24, 0), k % 2 === 0 ? reedMat : goldLeafMat);
      tuft.position.y = h;
      stalk.add(tuft);
      root.add(stalk);
      reeds.push(stalk);
    }
  }

  // 3 Canais hidráulicos e suas 3 comportas
  const valveSpecs = [
    { x: -4.2, z: 6.2, canalPos: [-0.5, 5.4], canalSize: [7.2, 0.48], canalRot: -0.2 },
    { x: 3.2, z: 9.6, canalPos: [3.2, 7.2], canalSize: [0.52, 4.8], canalRot: 0 },
    { x: 11.4, z: 3.2, canalPos: [7.4, 3.9], canalSize: [7.8, 0.48], canalRot: 0.17 },
  ];

  let solved = false;
  const valveStates = valveSpecs.map((vs) => {
    const canalMat = new THREE.MeshStandardMaterial({
      color: 0x3a434a,
      emissive: 0x0b2a2d,
      emissiveIntensity: 0.15,
      roughness: 0.25,
    });
    const canal = new THREE.Mesh(new THREE.BoxGeometry(vs.canalSize[0], 0.08, vs.canalSize[1]), canalMat);
    canal.position.set(vs.canalPos[0], 0.05, vs.canalPos[1]);
    canal.rotation.y = vs.canalRot;
    root.add(canal);

    const ped = createInteractivePedestal(vs.x, vs.z, 0x38b29b);
    const wheel = new THREE.Mesh(new THREE.TorusGeometry(0.36, 0.055, 8, 20), brassMat);
    wheel.position.y = 1.4;
    ped.group.add(wheel);
    root.add(ped.group);

    return { open: false, canalMat, ringMat: ped.ringMat, wheel, ped, x: vs.x, z: vs.z };
  });

  const interactables: Interactable[] = valveStates.map((st, idx) => ({
    id: `f4-valve-${idx}`,
    floor: 4,
    mesh: st.ped.group,
    position: new THREE.Vector3(st.x, meta.footprint.y + 1.2, st.z),
    radius: 2.5,
    getLabel: () => (st.open ? `Comporta ${idx + 1} Aberta` : `Abrir Comporta Hidráulica ${idx + 1}`),
    isAvailable: () => !st.open,
    onInteract: () => {
      if (st.open) return;
      st.open = true;
      st.canalMat.color.setHex(0x3fd8c9);
      st.canalMat.emissive.setHex(0x28bfa8);
      st.canalMat.emissiveIntensity = 1.1;
      st.ringMat.color.setHex(0xffd66e);
      st.ringMat.emissive.setHex(0xf4bc42);
      ctx.audio.playWaterValve();

      const openCount = valveStates.filter((v) => v.open).length;
      (fountainJet.material as THREE.MeshBasicMaterial).opacity = openCount * 0.24;
      fountainWaterMat.emissiveIntensity = 0.4 + openCount * 0.35;

      if (openCount === valveStates.length) {
        solved = true;
        ctx.onFloorSolved(4);
      } else {
        ctx.onToast(`Comporta ${idx + 1} aberta (${openCount}/3 canais ativos).`, 'gold');
      }
    },
  }));

  const relicPos = new THREE.Vector3(13.6, 1.5, 9.4);
  const relicMesh = createFeatherRelic(relicPos);
  root.add(relicMesh);

  const floorLights = addFloorAmbientLights(root, meta.footprint.ambientHex, 1.8, 1.2, meta.footprint.height);

  const instance: FloorInstance = {
    meta,
    root,
    frontFacade: new THREE.Group(),
    interactables,
    obstacles: [{ minX: 0.8, maxX: 5.6, minZ: 2.2, maxZ: 7.0 }],
    relicMesh,
    relicPos,
    relicCollected: false,
    isSolved: () => solved,
    getProgressText: () => `${valveStates.filter((v) => v.open).length} / 3 comportas irrigadas`,
    floorLights,
    update(dt, elapsed) {
      reeds.forEach((r, i) => {
        r.rotation.z = Math.sin(elapsed * 1.6 + i * 0.7) * 0.07;
      });
      valveStates.forEach((st) => {
        if (st.open) st.wheel.rotation.z += dt * 3.2;
      });
      fountainJet.scale.y = 0.85 + Math.sin(elapsed * 5) * 0.15;
      animateRelic(instance, elapsed);
    },
  };
  return instance;
}

// ============================================================================
// ANDAR 05 — CÂMARA DAS ENGRENAGENS (3 Volantes de Fase + Turbina Central)
// ============================================================================
function buildFloor5GearChamber(ctx: FloorBuildContext): FloorInstance {
  const meta = FLOORS_META[4];
  const root = new THREE.Group();
  root.position.set(0, meta.footprint.y, 0);

  const brassMat = new THREE.MeshStandardMaterial({ map: ctx.textures.brushedBrass, roughness: 0.25, metalness: 0.88 });
  const darkIron = new THREE.MeshStandardMaterial({ color: 0x202630, roughness: 0.45, metalness: 0.8 });
  const cyanGlow = new THREE.MeshStandardMaterial({
    color: 0x4be3d2,
    emissive: 0x22baa8,
    emissiveIntensity: 1.1,
  });

  // Turbina central com engrenagem gigante dentada (-0.8, 3.6)
  const turbineGroup = new THREE.Group();
  turbineGroup.position.set(-0.8, 1.8, 3.6);
  const hub = new THREE.Mesh(new THREE.CylinderGeometry(1.15, 1.35, 3.2, 16), darkIron);
  turbineGroup.add(hub);
  const coreGlow = new THREE.Mesh(new THREE.CylinderGeometry(0.82, 0.82, 3.4, 16), cyanGlow);
  turbineGroup.add(coreGlow);

  const bigGear = createGearWheel(2.05, 14, brassMat);
  bigGear.rotation.x = Math.PI / 2;
  bigGear.position.y = -0.35;
  turbineGroup.add(bigGear);
  root.add(turbineGroup);

  // 4 Pistões hidráulicos laterais ritmados
  const pistons: THREE.Mesh[] = [];
  for (const [px, pz] of [
    [-9.2, -1.8],
    [-9.2, 5.2],
    [7.8, -1.8],
    [7.8, 5.2],
  ]) {
    const casing = new THREE.Mesh(new THREE.CylinderGeometry(0.45, 0.5, 4.2, 12), darkIron);
    casing.position.set(px, 2.1, pz);
    root.add(casing);
    const rod = new THREE.Mesh(new THREE.CylinderGeometry(0.22, 0.22, 2.6, 10), brassMat);
    rod.position.set(px, 2.0, pz);
    root.add(rod);
    pistons.push(rod);
  }

  // 3 Volantes de Fase sincronizáveis
  const wheelCoords: [number, number, number][] = [
    [-6.2, 4.4, 1.35],
    [-0.8, 7.2, 1.65],
    [4.6, 4.4, 1.95],
  ];

  let solved = false;
  const flywheels = wheelCoords.map(([wx, wz, speed]) => {
    const ped = createInteractivePedestal(wx, wz, 0x45c4b0);
    root.add(ped.group);

    // Arco verde alvo centrado exatamente em +Z (angle = 0)
    const targetArcMat = new THREE.MeshStandardMaterial({
      color: 0x52f2b8,
      emissive: 0x2fd69b,
      emissiveIntensity: 1.4,
    });
    for (let s = -3; s <= 3; s++) {
      const a = s * 0.24;
      const dot = new THREE.Mesh(new THREE.BoxGeometry(0.18, 0.08, 0.14), targetArcMat);
      dot.position.set(wx + Math.sin(a) * 0.82, 1.35, wz + Math.cos(a) * 0.82);
      dot.rotation.y = a;
      root.add(dot);
    }

    // Engrenagem com ponteiro dourado girando
    const rotor = new THREE.Group();
    rotor.position.set(wx, 1.48, wz);
    const gear = createGearWheel(0.62, 10, brassMat);
    gear.rotation.x = Math.PI / 2;
    rotor.add(gear);

    const needle = new THREE.Mesh(
      new THREE.BoxGeometry(0.14, 0.14, 0.85),
      new THREE.MeshStandardMaterial({ color: 0xffe07a, emissive: 0xe6a82e, emissiveIntensity: 1.2 })
    );
    needle.position.z = 0.42;
    rotor.add(needle);
    root.add(rotor);

    return {
      x: wx,
      z: wz,
      speed,
      angle: Math.random() * Math.PI * 2,
      locked: false,
      rotor,
      ped,
      misses: 0,
    };
  });

  const interactables: Interactable[] = flywheels.map((fw, idx) => ({
    id: `f5-flywheel-${idx}`,
    floor: 5,
    mesh: fw.ped.group,
    position: new THREE.Vector3(fw.x, meta.footprint.y + 1.3, fw.z),
    radius: 2.5,
    getLabel: () => (fw.locked ? `Volante ${idx + 1} Sincronizado` : `Travar Volante ${idx + 1} na Zona Verde`),
    isAvailable: () => !fw.locked,
    onInteract: () => {
      if (fw.locked) return;
      // Verifica distância angular até o arco verde (ângulo ~ PI/2 no espaço X/Z)
      // Ponteiro está em +Z (angle 0 -> +Z), arco verde está ao redor de +X/+Z -> vamos normalizar para zona frontal (+X/+Z)!
      const norm = Math.atan2(Math.sin(fw.angle), Math.cos(fw.angle));
      const tolerance = 1.05 + fw.misses * 0.25; // janela generosa e justa
      if (Math.abs(norm) <= tolerance) {
        fw.locked = true;
        fw.angle = 0;
        fw.ped.ringMat.color.setHex(0xffd66e);
        fw.ped.ringMat.emissive.setHex(0xf4bc42);
        ctx.audio.playMechanismClick();
        const done = flywheels.filter((f) => f.locked).length;
        if (done === flywheels.length) {
          solved = true;
          cyanGlow.color.setHex(0xffd66e);
          cyanGlow.emissive.setHex(0xf0b23a);
          ctx.onFloorSolved(5);
        } else {
          ctx.onToast(`Volante ${idx + 1} travado em fase! (${done}/3)`, 'gold');
        }
      } else {
        fw.misses++;
        ctx.audio.playError();
        ctx.onToast('Fora de fase! Acione quando o ponteiro dourado cruzar a faixa verde.', 'warn');
      }
    },
  }));

  const relicPos = new THREE.Vector3(-9.4, 1.4, 7.2);
  const relicMesh = createFeatherRelic(relicPos);
  root.add(relicMesh);

  const floorLights = addFloorAmbientLights(root, meta.footprint.ambientHex, -0.8, -0.4, meta.footprint.height);

  const instance: FloorInstance = {
    meta,
    root,
    frontFacade: new THREE.Group(),
    interactables,
    obstacles: [{ minX: -2.6, maxX: 1.0, minZ: 1.8, maxZ: 5.4 }],
    relicMesh,
    relicPos,
    relicCollected: false,
    isSolved: () => solved,
    getProgressText: () => `${flywheels.filter((f) => f.locked).length} / 3 volantes sincronizados`,
    floorLights,
    update(dt, elapsed) {
      bigGear.rotation.z += dt * (solved ? 1.4 : 0.35);
      pistons.forEach((p, i) => {
        p.position.y = 2.0 + Math.sin(elapsed * (solved ? 3.0 : 1.3) + i * 1.5) * 0.75;
      });
      flywheels.forEach((fw) => {
        if (!fw.locked) {
          fw.angle += dt * fw.speed;
        }
        fw.rotor.rotation.y = fw.angle;
      });
      animateRelic(instance, elapsed);
    },
  };
  return instance;
}

function createGearWheel(radius: number, teeth: number, mat: THREE.Material): THREE.Group {
  const g = new THREE.Group();
  const rim = new THREE.Mesh(new THREE.TorusGeometry(radius, radius * 0.14, 8, 24), mat);
  g.add(rim);
  const spokeA = new THREE.Mesh(new THREE.BoxGeometry(radius * 2, radius * 0.14, radius * 0.14), mat);
  const spokeB = new THREE.Mesh(new THREE.BoxGeometry(radius * 0.14, radius * 2, radius * 0.14), mat);
  g.add(spokeA, spokeB);

  for (let i = 0; i < teeth; i++) {
    const a = (i / teeth) * Math.PI * 2;
    const tooth = new THREE.Mesh(new THREE.BoxGeometry(radius * 0.22, radius * 0.24, radius * 0.16), mat);
    tooth.position.set(Math.cos(a) * (radius + radius * 0.14), Math.sin(a) * (radius + radius * 0.14), 0);
    tooth.rotation.z = a;
    g.add(tooth);
  }
  return g;
}
