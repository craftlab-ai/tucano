import * as THREE from 'three';
import { FLOORS_META, FloorInstance, Interactable } from '../types';
import {
  FloorBuildContext,
  addFloorAmbientLights,
  animateRelic,
  createFeatherRelic,
  createInteractivePedestal,
} from './floorsCommon';

export function buildUpperFloors(ctx: FloorBuildContext): FloorInstance[] {
  return [
    buildFloor6PrismLab(ctx),
    buildFloor7Amphitheater(ctx),
    buildFloor8Observatory(ctx),
    buildFloor9ScaleBridge(ctx),
    buildFloor10SolarCrown(ctx),
  ];
}

// ============================================================================
// ANDAR 06 — LABORATÓRIO DE PRISMAS (Feixe Solar 3D Dinâmico por 3 Prismas)
// ============================================================================
function buildFloor6PrismLab(ctx: FloorBuildContext): FloorInstance {
  const meta = FLOORS_META[5];
  const root = new THREE.Group();
  root.position.set(0, meta.footprint.y, 0);

  const brassMat = new THREE.MeshStandardMaterial({ map: ctx.textures.brushedBrass, roughness: 0.25, metalness: 0.85 });
  const crystalMat = new THREE.MeshStandardMaterial({
    color: 0x9cecff,
    emissive: 0x2688a8,
    emissiveIntensity: 0.65,
    roughness: 0.1,
    metalness: 0.35,
    transparent: true,
    opacity: 0.85,
  });

  // Coordenadas do circuito óptico (todas em área limpa fora do átrio!)
  const emitterPos = new THREE.Vector3(-8.2, 1.55, 6.8);
  const p1Pos = new THREE.Vector3(-2.4, 1.55, 6.8);
  const p2Pos = new THREE.Vector3(-2.4, 1.55, 2.0);
  const p3Pos = new THREE.Vector3(5.6, 1.55, 2.0);
  const receptorPos = new THREE.Vector3(5.6, 1.55, 6.8);

  // Emissor Solar
  const emPed = createInteractivePedestal(emitterPos.x, emitterPos.z, 0xffd26a);
  const emOrb = new THREE.Mesh(
    new THREE.SphereGeometry(0.36, 16, 16),
    new THREE.MeshStandardMaterial({ color: 0xfff3b0, emissive: 0xffc845, emissiveIntensity: 2.0 })
  );
  emOrb.position.y = 1.55;
  emPed.group.add(emOrb);
  root.add(emPed.group);

  // Receptor Óptico
  const recPed = createInteractivePedestal(receptorPos.x, receptorPos.z, 0x56ccf2);
  const recCrystalMat = new THREE.MeshStandardMaterial({
    color: 0x3b768f,
    emissive: 0x154154,
    emissiveIntensity: 0.5,
    roughness: 0.15,
    metalness: 0.4,
  });
  const recOct = new THREE.Mesh(new THREE.OctahedronGeometry(0.45, 0), recCrystalMat);
  recOct.position.y = 1.62;
  recPed.group.add(recOct);
  root.add(recPed.group);

  // Direções discretas (0: +X, 1: -Z, 2: -X, 3: +Z)
  const dirVectors = [
    new THREE.Vector3(1, 0, 0),
    new THREE.Vector3(0, 0, -1),
    new THREE.Vector3(-1, 0, 0),
    new THREE.Vector3(0, 0, 1),
  ];

  // Alvos: Prism1 -> dir 1 (-Z para P2), Prism2 -> dir 0 (+X para P3), Prism3 -> dir 3 (+Z para Receptor)
  const prisms = [
    { pos: p1Pos, dir: 3, targetDir: 1, rotor: new THREE.Group(), ped: createInteractivePedestal(p1Pos.x, p1Pos.z, 0x67d5f7) },
    { pos: p2Pos, dir: 2, targetDir: 0, rotor: new THREE.Group(), ped: createInteractivePedestal(p2Pos.x, p2Pos.z, 0x67d5f7) },
    { pos: p3Pos, dir: 1, targetDir: 3, rotor: new THREE.Group(), ped: createInteractivePedestal(p3Pos.x, p3Pos.z, 0x67d5f7) },
  ];

  prisms.forEach((p) => {
    root.add(p.ped.group);
    p.rotor.position.set(p.pos.x, 1.55, p.pos.z);
    const tri = new THREE.Mesh(new THREE.CylinderGeometry(0.42, 0.42, 0.95, 3), crystalMat);
    p.rotor.add(tri);
    // Seta de saída do feixe no prisma para leitura instantânea
    const nozzle = new THREE.Mesh(new THREE.ConeGeometry(0.14, 0.42, 6), brassMat);
    nozzle.rotation.z = -Math.PI / 2; // aponta +X em dir=0
    nozzle.position.x = 0.52;
    p.rotor.add(nozzle);
    root.add(p.rotor);
  });

  // 4 Segmentos de feixe luminoso dinâmicos (Emitter->P1 sempre ligado; P1->..., P2->..., P3->...)
  const beamMat = new THREE.MeshBasicMaterial({
    color: 0xffdf7a,
    transparent: true,
    opacity: 0.85,
    blending: THREE.AdditiveBlending,
  });
  const beamMeshes: THREE.Mesh[] = [];
  for (let i = 0; i < 4; i++) {
    const bm = new THREE.Mesh(new THREE.CylinderGeometry(0.075, 0.075, 1, 10), beamMat);
    root.add(bm);
    beamMeshes.push(bm);
  }

  function placeBeam(mesh: THREE.Mesh, from: THREE.Vector3, to: THREE.Vector3, visible: boolean): void {
    mesh.visible = visible;
    if (!visible) return;
    const diff = new THREE.Vector3().subVectors(to, from);
    const len = diff.length();
    mesh.position.copy(from).addScaledVector(diff, 0.5);
    mesh.scale.set(1, len, 1);
    mesh.quaternion.setFromUnitVectors(new THREE.Vector3(0, 1, 0), diff.normalize());
  }

  let solved = false;
  let reachedCount = 1;

  function recomputeBeams(): void {
    // Segmento 0: Emissor -> P1
    placeBeam(beamMeshes[0], emitterPos, p1Pos, true);
    reachedCount = 1;

    // Segmento 1: saindo de P1
    const p1Hit = prisms[0].dir === prisms[0].targetDir;
    const end1 = p1Hit ? p2Pos : p1Pos.clone().addScaledVector(dirVectors[prisms[0].dir], 3.4);
    placeBeam(beamMeshes[1], p1Pos, end1, true);
    prisms[0].ped.ringMat.color.setHex(p1Hit ? 0xffd66e : 0x67d5f7);

    // Segmento 2: saindo de P2 (só se P1 acertou P2!)
    const p2Hit = p1Hit && prisms[1].dir === prisms[1].targetDir;
    const end2 = p2Hit ? p3Pos : p2Pos.clone().addScaledVector(dirVectors[prisms[1].dir], 3.4);
    placeBeam(beamMeshes[2], p2Pos, end2, p1Hit);
    prisms[1].ped.ringMat.color.setHex(p2Hit ? 0xffd66e : 0x67d5f7);
    if (p1Hit) reachedCount = 2;

    // Segmento 3: saindo de P3 (só se P2 acertou P3!)
    const p3Hit = p2Hit && prisms[2].dir === prisms[2].targetDir;
    const end3 = p3Hit ? receptorPos : p3Pos.clone().addScaledVector(dirVectors[prisms[2].dir], 3.4);
    placeBeam(beamMeshes[3], p3Pos, end3, p2Hit);
    prisms[2].ped.ringMat.color.setHex(p3Hit ? 0xffd66e : 0x67d5f7);
    if (p2Hit) reachedCount = 3;

    if (p3Hit) {
      reachedCount = 4;
      recCrystalMat.color.setHex(0xffe07a);
      recCrystalMat.emissive.setHex(0xf4b63d);
      recCrystalMat.emissiveIntensity = 1.8;
      if (!solved) {
        solved = true;
        ctx.onFloorSolved(6);
      }
    }
  }

  recomputeBeams();

  const interactables: Interactable[] = prisms.map((p, idx) => ({
    id: `f6-prism-${idx}`,
    floor: 6,
    mesh: p.ped.group,
    position: new THREE.Vector3(p.pos.x, meta.footprint.y + 1.3, p.pos.z),
    radius: 2.5,
    getLabel: () => (solved ? `Prisma ${idx + 1} Alinhado` : `Girar Prisma Óptico ${idx + 1} (90°)`),
    isAvailable: () => !solved,
    onInteract: () => {
      if (solved) return;
      p.dir = (p.dir + 1) % 4;
      ctx.audio.playPrismCrystal();
      recomputeBeams();
    },
  }));

  const relicPos = new THREE.Vector3(-10.8, 1.4, 8.2);
  const relicMesh = createFeatherRelic(relicPos);
  root.add(relicMesh);

  const floorLights = addFloorAmbientLights(root, meta.footprint.ambientHex, -1.2, 0.5, meta.footprint.height);

  const instance: FloorInstance = {
    meta,
    root,
    frontFacade: new THREE.Group(),
    interactables,
    obstacles: [],
    relicMesh,
    relicPos,
    relicCollected: false,
    isSolved: () => solved,
    getProgressText: () =>
      solved ? 'Circuito óptico completo até o Receptor' : `Feixe atingiu ${reachedCount} / 4 nós ópticos`,
    floorLights,
    update(dt, elapsed) {
      prisms.forEach((p) => {
        // dir 0 -> rotY 0 (+X), dir 1 -> +PI/2 (-Z), dir 2 -> PI (-X), dir 3 -> -PI/2 (+Z)
        const targetRot = p.dir * (Math.PI / 2);
        let diff = targetRot - p.rotor.rotation.y;
        while (diff > Math.PI) diff -= Math.PI * 2;
        while (diff < -Math.PI) diff += Math.PI * 2;
        p.rotor.rotation.y += diff * Math.min(1, dt * 10);
      });
      recOct.rotation.y = elapsed * (solved ? 2.4 : 0.7);
      animateRelic(instance, elapsed);
    },
  };
  return instance;
}

// ============================================================================
// ANDAR 07 — ANFITEATRO DO SILÊNCIO (4 Monólitos Acústicos Harmônicos)
// ============================================================================
function buildFloor7Amphitheater(ctx: FloorBuildContext): FloorInstance {
  const meta = FLOORS_META[6];
  const root = new THREE.Group();
  root.position.set(0, meta.footprint.y, 0);

  const woodMat = new THREE.MeshStandardMaterial({ map: ctx.textures.warmWood, roughness: 0.6 });
  const obsidianMat = new THREE.MeshStandardMaterial({ color: 0x181b24, roughness: 0.25, metalness: 0.55 });
  const brassMat = new THREE.MeshStandardMaterial({ map: ctx.textures.brushedBrass, roughness: 0.25, metalness: 0.85 });

  // Arquibancada acústica em 3 degraus ao fundo direito/esquerdo do palco
  for (let tier = 0; tier < 3; tier++) {
    const seat = new THREE.Mesh(new THREE.BoxGeometry(15.5, 0.36, 1.3), woodMat);
    seat.position.set(1.3, 0.18 + tier * 0.36, 8.8 - tier * 1.15);
    seat.receiveShadow = true;
    root.add(seat);
  }

  // Sequência harmônica alvo (4 notas: 0 -> 2 -> 1 -> 3)
  const sequence = [0, 2, 1, 3];
  const monoPositions: [number, number, string][] = [
    [-4.6, 3.3, 'I (Dó)'],
    [-0.6, 2.5, 'II (Mi)'],
    [3.4, 2.5, 'III (Sol)'],
    [7.4, 3.3, 'IV (Dó Agudo)'],
  ];

  let progress = 0;
  let solved = false;
  let demoTimer = 0;
  let demoActive = true;
  let lastDemoStep = -1;

  const monoliths = monoPositions.map(([mx, mz, label], idx) => {
    const ped = createInteractivePedestal(mx, mz, 0xd6935a);
    root.add(ped.group);

    const pillar = new THREE.Mesh(new THREE.BoxGeometry(0.75, 2.8 + idx * 0.25, 0.52), obsidianMat);
    pillar.position.set(mx, 1.4 + idx * 0.125, mz);
    pillar.castShadow = true;
    root.add(pillar);

    const pulseMat = new THREE.MeshStandardMaterial({
      color: 0xffd27a,
      emissive: 0xf4a836,
      emissiveIntensity: 0.25,
    });
    const inlay = new THREE.Mesh(new THREE.BoxGeometry(0.16, 2.2 + idx * 0.2, 0.58), pulseMat);
    inlay.position.set(mx, 1.4 + idx * 0.1, mz);
    root.add(inlay);

    const halo = new THREE.Mesh(
      new THREE.TorusGeometry(0.78, 0.05, 8, 24),
      new THREE.MeshBasicMaterial({ color: 0xffdf82, transparent: true, opacity: 0.0 })
    );
    halo.rotation.x = Math.PI / 2;
    halo.position.set(mx, 0.4, mz);
    root.add(halo);

    return { mx, mz, label, ped, pulseMat, halo, flash: 0 };
  });

  // Púlpito Mestre para repetir a sequência acústica quando quiser
  const lectern = createInteractivePedestal(1.3, 5.2, 0xffd27a);
  const tuningFork = new THREE.Mesh(new THREE.TorusGeometry(0.32, 0.05, 8, 18, Math.PI), brassMat);
  tuningFork.rotation.z = Math.PI;
  tuningFork.position.y = 1.55;
  lectern.group.add(tuningFork);
  root.add(lectern.group);

  const triggerMonolithPulse = (mIdx: number, playAudio: boolean) => {
    monoliths[mIdx].flash = 1.0;
    if (playAudio) ctx.audio.playAcousticNote(mIdx);
  };

  const interactables: Interactable[] = [
    {
      id: 'f7-lectern',
      floor: 7,
      mesh: lectern.group,
      position: new THREE.Vector3(1.3, meta.footprint.y + 1.2, 5.2),
      radius: 2.5,
      getLabel: () => 'Ouvir Sequência Harmônica (I → III → II → IV)',
      isAvailable: () => !solved,
      onInteract: () => {
        demoActive = true;
        demoTimer = 0;
        lastDemoStep = -1;
        ctx.onToast('Reproduzindo a sequência harmônica: observe os pulsos e ouça as notas.', 'info');
      },
    },
    ...monoliths.map((m, idx) => ({
      id: `f7-mono-${idx}`,
      floor: 7,
      mesh: m.ped.group,
      position: new THREE.Vector3(m.mx, meta.footprint.y + 1.4, m.mz),
      radius: 2.4,
      getLabel: () => (solved ? `Monólito ${m.label} Ressonante` : `Tocar Monólito ${m.label}`),
      isAvailable: () => !solved,
      onInteract: () => {
        if (solved) return;
        demoActive = false;
        triggerMonolithPulse(idx, true);
        if (sequence[progress] === idx) {
          progress++;
          m.ped.ringMat.color.setHex(0x63e6be);
          if (progress === sequence.length) {
            solved = true;
            ctx.onFloorSolved(7);
          } else {
            ctx.onToast(`Nota correta (${progress}/4)!`, 'gold');
          }
        } else {
          progress = 0;
          monoliths.forEach((mm) => mm.ped.ringMat.color.setHex(0xd6935a));
          ctx.audio.playError();
          ctx.onToast('Dissonância! Consulte o Púlpito Mestre (ordem: I → III → II → IV).', 'warn');
        }
      },
    })),
  ];

  const relicPos = new THREE.Vector3(11.2, 1.7, 8.6);
  const relicMesh = createFeatherRelic(relicPos);
  root.add(relicMesh);

  const floorLights = addFloorAmbientLights(root, meta.footprint.ambientHex, 1.3, 0.3, meta.footprint.height);

  const instance: FloorInstance = {
    meta,
    root,
    frontFacade: new THREE.Group(),
    interactables,
    obstacles: [],
    relicMesh,
    relicPos,
    relicCollected: false,
    isSolved: () => solved,
    getProgressText: () => (solved ? 'Acorde harmônico completo (4/4)' : `Notas em sequência: ${progress} / 4`),
    floorLights,
    update(dt, elapsed) {
      // Loop visual suave demonstrando a ordem no palco
      if (!solved && demoActive) {
        demoTimer += dt;
        const stepFloat = demoTimer / 0.85;
        const stepIdx = Math.floor(stepFloat);
        if (stepIdx < sequence.length && stepIdx !== lastDemoStep) {
          lastDemoStep = stepIdx;
          triggerMonolithPulse(sequence[stepIdx], false);
        } else if (stepIdx >= sequence.length + 2) {
          demoTimer = 0;
          lastDemoStep = -1;
        }
      }

      monoliths.forEach((m) => {
        m.flash = Math.max(0, m.flash - dt * 1.45);
        m.pulseMat.emissiveIntensity = solved ? 1.5 + Math.sin(elapsed * 3) * 0.25 : 0.25 + m.flash * 2.2;
        const hMat = m.halo.material as THREE.MeshBasicMaterial;
        hMat.opacity = solved ? 0.5 : m.flash * 0.85;
        m.halo.position.y = solved ? 1.5 + Math.sin(elapsed * 2) * 0.3 : 0.4 + (1 - m.flash) * 2.4;
      });
      animateRelic(instance, elapsed);
    },
  };
  return instance;
}

// ============================================================================
// ANDAR 08 — OBSERVATÓRIO CARTOGRÁFICO (Astrolábio Celeste de 3 Anéis)
// ============================================================================
function buildFloor8Observatory(ctx: FloorBuildContext): FloorInstance {
  const meta = FLOORS_META[7];
  const root = new THREE.Group();
  root.position.set(0, meta.footprint.y, 0);

  const brassMat = new THREE.MeshStandardMaterial({ map: ctx.textures.brushedBrass, roughness: 0.22, metalness: 0.9 });

  // Mapa estelar circular embutido no piso (centro -0.6, 4.0)
  const mapCenter = new THREE.Vector3(-0.6, 0.04, 4.0);
  const starDisk = new THREE.Mesh(
    new THREE.CircleGeometry(4.2, 42),
    new THREE.MeshStandardMaterial({
      map: ctx.textures.starMap,
      emissiveMap: ctx.textures.starMap,
      emissive: 0x8bb6ff,
      emissiveIntensity: 0.55,
      roughness: 0.25,
    })
  );
  starDisk.rotation.x = -Math.PI / 2;
  starDisk.position.copy(mapCenter);
  root.add(starDisk);

  // Linha luminosa do Meridiano Dourado (apontando para +Z)
  const meridianLine = new THREE.Mesh(
    new THREE.BoxGeometry(0.12, 0.06, 4.3),
    new THREE.MeshBasicMaterial({ color: 0xffe07a })
  );
  meridianLine.position.set(mapCenter.x, 0.07, mapCenter.z + 2.15);
  root.add(meridianLine);

  // Astrolábio suspenso de 3 anéis concêntricos
  const astroCenter = new THREE.Group();
  astroCenter.position.set(mapCenter.x, 2.25, mapCenter.z);
  root.add(astroCenter);

  const ringSpecs = [
    { name: 'Anel Externo', radius: 3.1, initStep: 2, consoleX: -7.2, consoleZ: 4.5 },
    { name: 'Anel Mediano', radius: 2.3, initStep: 4, consoleX: -0.6, consoleZ: 8.6 },
    { name: 'Anel Interno', radius: 1.5, initStep: 1, consoleX: 6.0, consoleZ: 4.5 },
  ];

  let solved = false;
  const rings = ringSpecs.map((rs) => {
    const pivot = new THREE.Group();
    const torus = new THREE.Mesh(new THREE.TorusGeometry(rs.radius, 0.09, 10, 40), brassMat);
    torus.rotation.x = Math.PI / 2;
    pivot.add(torus);

    // Joia estelar na borda +Z do anel (precisa alinhar ao meridiano +Z -> step === 0!)
    const jewelMat = new THREE.MeshStandardMaterial({
      color: 0x7ab8ff,
      emissive: 0x458cff,
      emissiveIntensity: 1.5,
    });
    const jewel = new THREE.Mesh(new THREE.OctahedronGeometry(0.28, 0), jewelMat);
    jewel.position.set(0, 0, rs.radius);
    pivot.add(jewel);
    astroCenter.add(pivot);

    const ped = createInteractivePedestal(rs.consoleX, rs.consoleZ, 0x7aa7ff);
    root.add(ped.group);

    return {
      ...rs,
      step: rs.initStep,
      currentRot: (rs.initStep * Math.PI) / 3,
      pivot,
      jewelMat,
      ped,
    };
  });

  const interactables: Interactable[] = rings.map((r, idx) => ({
    id: `f8-ring-${idx}`,
    floor: 8,
    mesh: r.ped.group,
    position: new THREE.Vector3(r.consoleX, meta.footprint.y + 1.2, r.consoleZ),
    radius: 2.5,
    getLabel: () => (r.step === 0 ? `${r.name} no Meridiano` : `Girar ${r.name} do Astrolábio (+60°)`),
    isAvailable: () => !solved,
    onInteract: () => {
      if (solved) return;
      r.step = (r.step + 1) % 6;
      ctx.audio.playPrismCrystal();
      const aligned = r.step === 0;
      r.jewelMat.color.setHex(aligned ? 0xffe27a : 0x7ab8ff);
      r.jewelMat.emissive.setHex(aligned ? 0xf5b83d : 0x458cff);
      r.ped.ringMat.color.setHex(aligned ? 0x63e6be : 0x7aa7ff);

      if (rings.every((x) => x.step === 0)) {
        solved = true;
        ctx.onFloorSolved(8);
      } else if (aligned) {
        ctx.onToast(`${r.name} travado no Meridiano Celeste!`, 'gold');
      }
    },
  }));

  const relicPos = new THREE.Vector3(-10.2, 1.4, 7.6);
  const relicMesh = createFeatherRelic(relicPos);
  root.add(relicMesh);

  const floorLights = addFloorAmbientLights(root, meta.footprint.ambientHex, -0.6, 0, meta.footprint.height);

  const instance: FloorInstance = {
    meta,
    root,
    frontFacade: new THREE.Group(),
    interactables,
    obstacles: [],
    relicMesh,
    relicPos,
    relicCollected: false,
    isSolved: () => solved,
    getProgressText: () => `${rings.filter((r) => r.step === 0).length} / 3 anéis no meridiano`,
    floorLights,
    update(dt, elapsed) {
      rings.forEach((r, idx) => {
        const want = (r.step * Math.PI) / 3;
        let diff = want - r.currentRot;
        while (diff > Math.PI) diff -= Math.PI * 2;
        while (diff < -Math.PI) diff += Math.PI * 2;
        r.currentRot += diff * Math.min(1, dt * 7);
        r.pivot.rotation.y = r.currentRot;
        r.pivot.position.y = Math.sin(elapsed * 1.4 + idx) * 0.14;
      });
      animateRelic(instance, elapsed);
    },
  };
  return instance;
}

// ============================================================================
// ANDAR 09 — CÂMARA DA BALANÇA (Ponte Suspensa + Simetria Alternada Oeste/Leste)
// ============================================================================
function buildFloor9ScaleBridge(ctx: FloorBuildContext): FloorInstance {
  const meta = FLOORS_META[8];
  const root = new THREE.Group();
  root.position.set(0, meta.footprint.y, 0);

  const brassMat = new THREE.MeshStandardMaterial({ map: ctx.textures.brushedBrass, roughness: 0.24, metalness: 0.9 });
  const glassBridgeMat = new THREE.MeshStandardMaterial({
    color: 0xaee6ff,
    emissive: 0x2a5675,
    emissiveIntensity: 0.45,
    transparent: true,
    opacity: 0.58,
    roughness: 0.1,
    metalness: 0.3,
  });

  // Passarela iluminada de vidro & latão ligando ala Oeste e ala Leste
  const bridgeDeck = new THREE.Mesh(new THREE.BoxGeometry(10.8, 0.14, 3.6), glassBridgeMat);
  bridgeDeck.position.set(0, 0.08, 4.4);
  root.add(bridgeDeck);

  for (const rz of [2.65, 6.15]) {
    const edge = new THREE.Mesh(new THREE.BoxGeometry(10.8, 0.14, 0.14), brassMat);
    edge.position.set(0, 0.14, rz);
    root.add(edge);
  }

  // Dois pratos monumentais de balança suspensos nos flancos da ponte
  const giantBeam = new THREE.Group();
  giantBeam.position.set(0, 4.3, 4.4);
  const crossBar = new THREE.Mesh(new THREE.BoxGeometry(14.6, 0.24, 0.28), brassMat);
  giantBeam.add(crossBar);

  for (const side of [-1, 1]) {
    const pan = new THREE.Mesh(new THREE.CylinderGeometry(1.7, 1.3, 0.28, 24), brassMat);
    pan.position.set(side * 6.8, -2.1, 0);
    giantBeam.add(pan);
    const cable = new THREE.Mesh(new THREE.CylinderGeometry(0.05, 0.05, 2.1, 8), brassMat);
    cable.position.set(side * 6.8, -1.05, 0);
    giantBeam.add(cable);
  }
  root.add(giantBeam);

  // 4 Estabilizadores de Simetria (2 Oeste, 2 Leste) — ativar alternando Lado!
  const nodes = [
    { side: 'Oeste' as const, x: -7.8, z: 6.4, active: false, ped: createInteractivePedestal(-7.8, 6.4, 0xe5b85c) },
    { side: 'Oeste' as const, x: -7.8, z: 1.8, active: false, ped: createInteractivePedestal(-7.8, 1.8, 0xe5b85c) },
    { side: 'Leste' as const, x: 7.8, z: 6.4, active: false, ped: createInteractivePedestal(7.8, 6.4, 0xe5b85c) },
    { side: 'Leste' as const, x: 7.8, z: 1.8, active: false, ped: createInteractivePedestal(7.8, 1.8, 0xe5b85c) },
  ];

  nodes.forEach((n) => {
    const crystal = new THREE.Mesh(
      new THREE.OctahedronGeometry(0.36, 0),
      new THREE.MeshStandardMaterial({ color: 0xffd578, emissive: 0xd99b2c, emissiveIntensity: 0.7 })
    );
    crystal.position.y = 1.65;
    n.ped.group.add(crystal);
    root.add(n.ped.group);
  });

  let lastSide: 'Oeste' | 'Leste' | null = null;
  let solved = false;
  let tiltAngle = 0;

  const interactables: Interactable[] = nodes.map((n, idx) => ({
    id: `f9-node-${idx}`,
    floor: 9,
    mesh: n.ped.group,
    position: new THREE.Vector3(n.x, meta.footprint.y + 1.3, n.z),
    radius: 2.5,
    getLabel: () => (n.active ? `Estabilizador ${n.side} Ativo` : `Ativar Estabilizador (${n.side})`),
    isAvailable: () => !n.active,
    onInteract: () => {
      if (n.active || solved) return;
      if (lastSide === n.side) {
        ctx.audio.playError();
        tiltAngle = n.side === 'Oeste' ? 0.24 : -0.24;
        const other = n.side === 'Oeste' ? 'Leste' : 'Oeste';
        ctx.onToast(`Simetria em risco! Atravesse a ponte e ative um estabilizador da ala ${other}.`, 'warn');
        return;
      }
      n.active = true;
      lastSide = n.side;
      n.ped.ringMat.color.setHex(0x63e6be);
      n.ped.ringMat.emissive.setHex(0x38d9a9);
      ctx.audio.playMechanismClick();

      const count = nodes.filter((x) => x.active).length;
      if (count === nodes.length) {
        solved = true;
        ctx.onFloorSolved(9);
      } else {
        const nextSide = n.side === 'Oeste' ? 'Leste' : 'Oeste';
        ctx.onToast(`Estabilizador ${n.side} travado (${count}/4). Próximo: ala ${nextSide}.`, 'gold');
      }
    },
  }));

  const relicPos = new THREE.Vector3(0, 1.4, 8.2);
  const relicMesh = createFeatherRelic(relicPos);
  root.add(relicMesh);

  const floorLights = addFloorAmbientLights(root, meta.footprint.ambientHex, 0, 0, meta.footprint.height);

  const instance: FloorInstance = {
    meta,
    root,
    frontFacade: new THREE.Group(),
    interactables,
    obstacles: [],
    relicMesh,
    relicPos,
    relicCollected: false,
    isSolved: () => solved,
    getProgressText: () => {
      const done = nodes.filter((x) => x.active).length;
      if (solved) return 'Ponte da Balança em simetria absoluta';
      const next = lastSide ? (lastSide === 'Oeste' ? 'Leste' : 'Oeste') : 'Oeste ou Leste';
      return `${done} / 4 estabilizadores • Próxima ala: ${next}`;
    },
    floorLights,
    update(dt, elapsed) {
      const westCount = nodes.filter((x) => x.side === 'Oeste' && x.active).length;
      const eastCount = nodes.filter((x) => x.side === 'Leste' && x.active).length;
      const naturalTilt = (westCount - eastCount) * 0.08;
      tiltAngle = THREE.MathUtils.lerp(tiltAngle, naturalTilt, Math.min(1, dt * 4));
      giantBeam.rotation.z = tiltAngle + Math.sin(elapsed * 1.5) * (solved ? 0.004 : 0.02);
      animateRelic(instance, elapsed);
    },
  };
  return instance;
}

// ============================================================================
// ANDAR 10 — COROA SOLAR (Cobertura Panorâmica & Altar da Pena de Maat)
// ============================================================================
function buildFloor10SolarCrown(ctx: FloorBuildContext): FloorInstance {
  const meta = FLOORS_META[9];
  const root = new THREE.Group();
  root.position.set(0, meta.footprint.y, 0);

  const brassMat = new THREE.MeshStandardMaterial({ map: ctx.textures.brushedBrass, roughness: 0.2, metalness: 0.92 });
  const obsidianMat = new THREE.MeshStandardMaterial({
    map: ctx.textures.obsidianTile,
    roughness: 0.15,
    metalness: 0.45,
  });

  // Plataforma circular elevada em obsidiana & latão no centro do terraço
  const dais = new THREE.Mesh(new THREE.CylinderGeometry(4.4, 4.9, 0.48, 36), obsidianMat);
  dais.position.set(0, 0.24, 1.2);
  dais.receiveShadow = true;
  root.add(dais);

  const daisRing = new THREE.Mesh(new THREE.TorusGeometry(4.45, 0.1, 10, 40), brassMat);
  daisRing.rotation.x = Math.PI / 2;
  daisRing.position.set(0, 0.48, 1.2);
  root.add(daisRing);

  // Monumento flutuante "A Pena de Maat" no Altar da Coroa Solar
  const altarPed = createInteractivePedestal(0, 1.2, 0xffd166);
  root.add(altarPed.group);

  const featherMonument = createFeatherRelic(new THREE.Vector3(0, 2.75, 1.2));
  featherMonument.scale.setScalar(1.85);
  root.add(featherMonument);

  const solarRingOuter = new THREE.Mesh(new THREE.TorusGeometry(2.05, 0.07, 12, 36), brassMat);
  solarRingOuter.position.set(0, 2.75, 1.2);
  root.add(solarRingOuter);

  const solarRingInner = new THREE.Mesh(new THREE.TorusGeometry(1.5, 0.06, 10, 32), brassMat);
  solarRingInner.position.set(0, 2.75, 1.2);
  root.add(solarRingInner);

  // 4 Braseiros Solares nos cantos da cobertura
  const flames: THREE.Mesh[] = [];
  for (const [bx, bz] of [
    [-7.6, -5.2],
    [7.6, -5.2],
    [-7.6, 7.6],
    [7.6, 7.6],
  ]) {
    const bowl = new THREE.Mesh(new THREE.CylinderGeometry(0.65, 0.42, 0.95, 12), brassMat);
    bowl.position.set(bx, 0.48, bz);
    root.add(bowl);

    const flame = new THREE.Mesh(
      new THREE.ConeGeometry(0.42, 1.25, 8),
      new THREE.MeshBasicMaterial({ color: 0xffcf5c, transparent: true, opacity: 0.35 })
    );
    flame.position.set(bx, 1.48, bz);
    root.add(flame);
    flames.push(flame);
  }

  let solved = false;

  const interactables: Interactable[] = [
    {
      id: 'f10-solar-altar',
      floor: 10,
      mesh: altarPed.group,
      position: new THREE.Vector3(0, meta.footprint.y + 1.5, 1.2),
      radius: 3.3,
      getLabel: () => {
        if (solved) return 'Farol de Maat em Plena Aurora';
        const lower = ctx.getSolvedLowerCount();
        return lower >= 9
          ? 'Acender o Farol da Pena de Maat (Despertar Aurora)'
          : `Altar da Coroa Solar (${lower}/9 andares inferiores equilibrados)`;
      },
      isAvailable: () => !solved,
      onInteract: () => {
        if (solved) return;
        const lower = ctx.getSolvedLowerCount();
        if (lower < 9) {
          ctx.audio.playError();
          ctx.onToast(
            `Ainda faltam ${9 - lower} andar(es) inferiores em Isfet. Restaure os 9 pavimentos para despertar o Farol!`,
            'warn'
          );
          return;
        }
        solved = true;
        altarPed.ringMat.color.setHex(0xfff1a8);
        altarPed.ringMat.emissive.setHex(0xffd046);
        ctx.onFloorSolved(10);
        ctx.onVictoryTriggered();
      },
    },
  ];

  const relicPos = new THREE.Vector3(8.8, 1.5, 8.2);
  const relicMesh = createFeatherRelic(relicPos);
  root.add(relicMesh);

  const floorLights = addFloorAmbientLights(root, meta.footprint.ambientHex, 0, 0.3, meta.footprint.height);

  const instance: FloorInstance = {
    meta,
    root,
    frontFacade: new THREE.Group(),
    interactables,
    obstacles: [],
    relicMesh,
    relicPos,
    relicCollected: false,
    isSolved: () => solved,
    getProgressText: () =>
      solved ? 'FAROL DE MAAT ACESO • 100% EQUILÍBRIO' : `${ctx.getSolvedLowerCount()} / 9 andares inferiores prontos`,
    floorLights,
    update(_dt, elapsed, maatRatio) {
      featherMonument.rotation.y = elapsed * (solved ? 1.8 : 0.75);
      featherMonument.position.y = 2.75 + Math.sin(elapsed * 2.0) * 0.22;
      solarRingOuter.rotation.x = elapsed * 0.6;
      solarRingOuter.rotation.y = elapsed * 0.45;
      solarRingInner.rotation.y = -elapsed * 0.85;
      solarRingInner.rotation.z = elapsed * 0.5;

      flames.forEach((fl, i) => {
        const mat = fl.material as THREE.MeshBasicMaterial;
        mat.opacity = solved ? 0.92 : 0.2 + maatRatio * 0.55;
        const s = (solved ? 1.35 : 0.65 + maatRatio * 0.5) + Math.sin(elapsed * 6 + i) * 0.1;
        fl.scale.set(1, s, 1);
      });
      animateRelic(instance, elapsed);
    },
  };
  return instance;
}
