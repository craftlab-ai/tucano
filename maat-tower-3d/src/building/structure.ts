import * as THREE from 'three';
import { ProceduralTextureSet, createFloorSignTexture } from '../textures';
import {
  ATRIUM_CENTER,
  ATRIUM_RADIUS,
  ELEVATOR_POS,
  FLOORS_META,
  FloorMetadata,
  STAIR_POS,
  TOTAL_BUILDING_HEIGHT,
} from '../types';

export interface BuildingCore {
  root: THREE.Group;
  elevatorCabin: THREE.Group;
  elevatorCounterweight: THREE.Mesh;
  pendulumGroup: THREE.Group;
  pendulumRings: THREE.Mesh[];
  pendulumCoreMat: THREE.MeshStandardMaterial;
  floorStatusBeacons: Map<number, THREE.MeshStandardMaterial>;
  frontFacadeGroups: Map<number, THREE.Group>;
  clickableFloorSlabs: THREE.Mesh[];
  updateCore: (
    dt: number,
    elapsed: number,
    maatRatio: number,
    elevatorY: number,
    cutawayProgress: number,
    activeFloor: number,
    isExploreMode: boolean
  ) => void;
}

/**
 * Cria a placa de piso com abertura circular para o Átrio do Pêndulo Central (Eixo de Maat)
 */
function createSlabWithAtriumHole(
  width: number,
  depth: number,
  thickness: number,
  offsetX: number,
  offsetZ: number,
  hasHole: boolean
): THREE.BufferGeometry {
  const hw = width / 2;
  const hd = depth / 2;
  const shape = new THREE.Shape();
  shape.moveTo(-hw, -hd);
  shape.lineTo(hw, -hd);
  shape.lineTo(hw, hd);
  shape.lineTo(-hw, hd);
  shape.closePath();

  if (hasHole) {
    // O furo do átrio está em coordenadas globais (ATRIUM_CENTER.x, ATRIUM_CENTER.z)
    // Como vamos girar ExtrudeGeometry por -PI/2 em X, shape Y -> -worldZ
    const localHoleX = ATRIUM_CENTER.x - offsetX;
    const localHoleY = -(ATRIUM_CENTER.z - offsetZ);
    const hole = new THREE.Path();
    hole.absarc(localHoleX, localHoleY, ATRIUM_RADIUS, 0, Math.PI * 2, true);
    shape.holes.push(hole);
  }

  const geo = new THREE.ExtrudeGeometry(shape, {
    depth: thickness,
    bevelEnabled: false,
    curveSegments: 24,
  });
  geo.rotateX(-Math.PI / 2);
  // Ajusta UVs para escala arquitetônica coerente
  const pos = geo.attributes.position;
  const uv = geo.attributes.uv;
  for (let i = 0; i < pos.count; i++) {
    uv.setXY(i, (pos.getX(i) + hw) / 8, (pos.getZ(i) + hd) / 8);
  }
  geo.computeVertexNormals();
  return geo;
}

/**
 * Constrói a estrutura arquitetônica escultural não genérica dos 10 andares:
 * volumes em balanço, cerâmica MAAT ondulada, brises, pêndulo central de 10 andares,
 * elevador panorâmico de vidro, escada helicoidal e fachada frontal destacável (Corte 3D).
 */
export function buildTowerStructure(scene: THREE.Scene, textures: ProceduralTextureSet): BuildingCore {
  const root = new THREE.Group();
  root.name = 'EdificioMaatStructure';

  const maatCeramicMat = new THREE.MeshStandardMaterial({
    map: textures.maatCeramic,
    bumpMap: textures.maatCeramicBump,
    bumpScale: 0.09,
    roughness: 0.28,
    metalness: 0.08,
  });
  const travertineMat = new THREE.MeshStandardMaterial({
    map: textures.travertine,
    bumpMap: textures.travertineBump,
    bumpScale: 0.08,
    roughness: 0.72,
    metalness: 0.05,
  });
  const concreteMat = new THREE.MeshStandardMaterial({
    map: textures.ribbedConcrete,
    bumpMap: textures.ribbedConcreteBump,
    bumpScale: 0.11,
    roughness: 0.78,
    metalness: 0.08,
  });
  const brassMat = new THREE.MeshStandardMaterial({
    map: textures.brushedBrass,
    roughness: 0.26,
    metalness: 0.86,
  });
  const darkMetalMat = new THREE.MeshStandardMaterial({
    color: 0x1e232e,
    roughness: 0.42,
    metalness: 0.78,
  });
  const glassMat = new THREE.MeshStandardMaterial({
    color: 0x99cce6,
    transparent: true,
    opacity: 0.24,
    roughness: 0.1,
    metalness: 0.65,
  });
  const warmWoodMat = new THREE.MeshStandardMaterial({
    map: textures.warmWood,
    roughness: 0.62,
    metalness: 0.04,
  });

  const floorStatusBeacons = new Map<number, THREE.MeshStandardMaterial>();
  const frontFacadeGroups = new Map<number, THREE.Group>();
  const clickableFloorSlabs: THREE.Mesh[] = [];

  // Materiais de piso variados por pavimento
  const floorMaterialsByIndex = (n: number): THREE.MeshStandardMaterial => {
    if (n === 1 || n === 2 || n === 10) {
      return new THREE.MeshStandardMaterial({
        map: textures.terrazzoLight,
        roughness: 0.35,
        metalness: 0.1,
      });
    }
    if (n === 3 || n === 5 || n === 9) {
      return new THREE.MeshStandardMaterial({
        map: textures.obsidianTile,
        roughness: 0.32,
        metalness: 0.22,
      });
    }
    if (n === 7) {
      return warmWoodMat;
    }
    if (n === 8) {
      return new THREE.MeshStandardMaterial({
        map: textures.terrazzoDark,
        roughness: 0.3,
        metalness: 0.18,
      });
    }
    return new THREE.MeshStandardMaterial({
      map: textures.travertine,
      roughness: 0.58,
      metalness: 0.08,
    });
  };

  // Constrói a casca arquitetônica única de cada um dos 10 andares
  for (const meta of FLOORS_META) {
    const fp = meta.footprint;
    const floorShell = new THREE.Group();
    floorShell.name = `FloorShell_${meta.code}`;
    floorShell.position.set(0, fp.y, 0);

    // 1. Laje principal com abertura circular central (exceto no andar 1 onde fica o espelho d'água!)
    const hasAtriumHole = meta.number >= 2 && meta.number <= 9;
    const slabThickness = 0.55;
    const slabGeo = createSlabWithAtriumHole(fp.width, fp.depth, slabThickness, fp.offsetX, fp.offsetZ, hasAtriumHole);
    const slab = new THREE.Mesh(slabGeo, floorMaterialsByIndex(meta.number));
    slab.position.set(fp.offsetX, -slabThickness + 0.02, fp.offsetZ);
    slab.receiveShadow = true;
    slab.castShadow = true;
    slab.userData = { floorNumber: meta.number };
    clickableFloorSlabs.push(slab);
    floorShell.add(slab);

    // Moldura arquitetônica de borda da laje (espessura escultural em travertino ou cerâmica)
    const rimMat = meta.number % 2 === 0 ? maatCeramicMat : travertineMat;
    const frontRim = new THREE.Mesh(new THREE.BoxGeometry(fp.width + 0.6, 0.58, 0.45), rimMat);
    frontRim.position.set(fp.offsetX, -0.26, fp.offsetZ + fp.depth / 2 + 0.12);
    frontRim.castShadow = true;
    floorShell.add(frontRim);

    const backRim = new THREE.Mesh(new THREE.BoxGeometry(fp.width + 0.6, 0.58, 0.45), rimMat);
    backRim.position.set(fp.offsetX, -0.26, fp.offsetZ - fp.depth / 2 - 0.12);
    floorShell.add(backRim);

    // Friso luminoso de status do andar na fachada (vermelho/âmbar -> dourado ao equilibrar)
    const statusMat = new THREE.MeshStandardMaterial({
      color: 0xd95f43,
      emissive: 0xc4452b,
      emissiveIntensity: 1.3,
      roughness: 0.25,
    });
    floorStatusBeacons.set(meta.number, statusMat);

    const statusStrip = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 1.2, 0.11, 0.12), statusMat);
    statusStrip.position.set(fp.offsetX, -0.02, fp.offsetZ + fp.depth / 2 + 0.36);
    floorShell.add(statusStrip);

    // Guarda-corpo circular em latão + vidro ao redor do poço do Átrio Central
    if (hasAtriumHole) {
      const railRing = new THREE.Mesh(new THREE.TorusGeometry(ATRIUM_RADIUS + 0.06, 0.07, 10, 32), brassMat);
      railRing.rotation.x = Math.PI / 2;
      railRing.position.set(ATRIUM_CENTER.x, 1.05, ATRIUM_CENTER.z);
      floorShell.add(railRing);

      const glassCylinder = new THREE.Mesh(
        new THREE.CylinderGeometry(ATRIUM_RADIUS + 0.05, ATRIUM_RADIUS + 0.05, 1.0, 28, 1, true),
        glassMat
      );
      glassCylinder.position.set(ATRIUM_CENTER.x, 0.52, ATRIUM_CENTER.z);
      floorShell.add(glassCylinder);
    }

    // 2. Paredes traseira e laterais com materialidade exclusiva de cada andar
    const wallH = fp.height - slabThickness;
    const wallMat = pickSideWallMaterial(meta, maatCeramicMat, travertineMat, concreteMat, warmWoodMat, darkMetalMat);

    // Parede traseira (exceto no 10º andar aberto e partes envidraçadas no 8º)
    if (meta.number < 10) {
      const backWall = new THREE.Mesh(new THREE.BoxGeometry(fp.width, wallH, 0.5), wallMat);
      backWall.position.set(fp.offsetX, wallH / 2, fp.offsetZ - fp.depth / 2);
      backWall.receiveShadow = true;
      backWall.castShadow = true;
      floorShell.add(backWall);

      // Placa arquitetônica luminosa do pavimento na parede de fundo
      const signTex = createFloorSignTexture(
        meta.code,
        meta.name,
        '#' + meta.footprint.accentColor.toString(16).padStart(6, '0')
      );
      const signMat = new THREE.MeshStandardMaterial({
        map: signTex,
        emissiveMap: signTex,
        emissive: 0xffffff,
        emissiveIntensity: 0.42,
        roughness: 0.35,
      });
      const signBoard = new THREE.Mesh(new THREE.PlaneGeometry(4.8, 1.5), signMat);
      signBoard.position.set(fp.offsetX, 2.75, fp.offsetZ - fp.depth / 2 + 0.32);
      floorShell.add(signBoard);
    }

    // Paredes/Colunas laterais (Esquerda e Direita) — variam por estilo arquitetônico
    buildSideWalls(floorShell, meta, wallH, wallMat, glassMat, brassMat, maatCeramicMat, travertineMat);

    // 3. FACHADA FRONTAL ESCULTURAL (em grupo separado para abrir suavemente no Corte 3D!)
    const frontFacade = buildFrontFacadeForFloor(
      meta,
      wallH,
      maatCeramicMat,
      travertineMat,
      concreteMat,
      brassMat,
      darkMetalMat,
      glassMat,
      warmWoodMat
    );
    frontFacadeGroups.set(meta.number, frontFacade);
    floorShell.add(frontFacade);

    // Colunas estruturais principais (4 cantos reforçados em latão/concreto)
    const cornerXs = [fp.offsetX - fp.width / 2 + 0.65, fp.offsetX + fp.width / 2 - 0.65];
    const cornerZs = [fp.offsetZ - fp.depth / 2 + 0.65, fp.offsetZ + fp.depth / 2 - 0.65];
    if (meta.number < 10) {
      for (const cx of cornerXs) {
        for (const cz of cornerZs) {
          const col = new THREE.Mesh(new THREE.BoxGeometry(0.62, wallH, 0.62), concreteMat);
          col.position.set(cx, wallH / 2, cz);
          col.castShadow = true;
          floorShell.add(col);
        }
      }
    }

    root.add(floorShell);
  }

  // Cobertura Escultural Ondulada no topo do 10º andar (Assinatura Arquitetônica MAAT!)
  buildSolarCrownCanopy(root, maatCeramicMat, brassMat);

  // =========================================================================
  // EIXO CENTRAL DE MAAT — PÊNDULO MONUMENTAL QUE ATRAVESSA OS 10 ANDARES
  // =========================================================================
  const pendulumGroup = new THREE.Group();
  pendulumGroup.position.set(ATRIUM_CENTER.x, TOTAL_BUILDING_HEIGHT - 1.2, ATRIUM_CENTER.z);

  // Cabo principal dourado descendo 50 metros pelo átrio
  const rodLen = TOTAL_BUILDING_HEIGHT - 6.8;
  const rod = new THREE.Mesh(new THREE.CylinderGeometry(0.11, 0.11, rodLen, 14), brassMat);
  rod.position.y = -rodLen / 2;
  pendulumGroup.add(rod);

  // Anéis giroscópicos em cada nível ao longo do pêndulo
  const pendulumRings: THREE.Mesh[] = [];
  const pendulumCoreMat = new THREE.MeshStandardMaterial({
    color: 0xe66445,
    emissive: 0xc94226,
    emissiveIntensity: 1.5,
    roughness: 0.2,
    metalness: 0.55,
  });

  for (let i = 1; i < FLOORS_META.length; i++) {
    const fm = FLOORS_META[i];
    const relY = fm.footprint.y + fm.footprint.height * 0.45 - (TOTAL_BUILDING_HEIGHT - 1.2);
    const ring = new THREE.Mesh(new THREE.TorusGeometry(1.15 + (i % 3) * 0.18, 0.06, 10, 28), brassMat);
    ring.position.y = relY;
    pendulumGroup.add(ring);
    pendulumRings.push(ring);

    const nodeOrb = new THREE.Mesh(new THREE.OctahedronGeometry(0.28, 0), pendulumCoreMat);
    nodeOrb.position.y = relY;
    pendulumGroup.add(nodeOrb);
  }

  // Prumo monumental de latão pairando acima do espelho d'água do 1º andar
  const bob = new THREE.Mesh(new THREE.ConeGeometry(0.95, 2.6, 8), brassMat);
  bob.rotation.x = Math.PI;
  bob.position.y = -rodLen - 1.1;
  pendulumGroup.add(bob);

  const bobRing = new THREE.Mesh(new THREE.TorusGeometry(1.35, 0.08, 12, 32), pendulumCoreMat);
  bobRing.rotation.x = Math.PI / 2;
  bobRing.position.y = -rodLen;
  pendulumGroup.add(bobRing);

  root.add(pendulumGroup);

  // =========================================================================
  // POÇO DO ELEVADOR PANORÂMICO DE VIDRO & LATÃO (10 ANDARES)
  // =========================================================================
  const shaftH = TOTAL_BUILDING_HEIGHT - 4.2;
  const shaftGroup = new THREE.Group();
  shaftGroup.position.set(ELEVATOR_POS.x, 0, ELEVATOR_POS.z);

  // 4 trilhos verticais em latão escuro
  for (const dx of [-1.45, 1.45]) {
    for (const dz of [-1.35, 1.35]) {
      const rail = new THREE.Mesh(new THREE.BoxGeometry(0.16, shaftH, 0.16), darkMetalMat);
      rail.position.set(dx, shaftH / 2, dz);
      shaftGroup.add(rail);
    }
  }
  // Envoltória de vidro translúcido do poço
  const shaftGlass = new THREE.Mesh(new THREE.BoxGeometry(2.86, shaftH, 2.66), glassMat);
  shaftGlass.position.set(0, shaftH / 2, 0);
  shaftGroup.add(shaftGlass);

  // Contrapeso do elevador que desliza em fase oposta
  const elevatorCounterweight = new THREE.Mesh(new THREE.BoxGeometry(0.42, 2.2, 1.4), brassMat);
  elevatorCounterweight.position.set(-1.15, shaftH * 0.5, 0);
  shaftGroup.add(elevatorCounterweight);

  // Cabine panorâmica iluminada
  const elevatorCabin = new THREE.Group();
  elevatorCabin.position.set(0, 0, 0);

  const cabFloor = new THREE.Mesh(new THREE.BoxGeometry(2.55, 0.18, 2.35), brassMat);
  cabFloor.position.y = 0.09;
  elevatorCabin.add(cabFloor);

  const cabRoof = new THREE.Mesh(new THREE.BoxGeometry(2.55, 0.18, 2.35), darkMetalMat);
  cabRoof.position.y = 2.92;
  elevatorCabin.add(cabRoof);

  const cabLightMat = new THREE.MeshStandardMaterial({
    color: 0xffe4a8,
    emissive: 0xf4c464,
    emissiveIntensity: 1.6,
  });
  const cabHalo = new THREE.Mesh(new THREE.BoxGeometry(2.1, 0.08, 1.9), cabLightMat);
  cabHalo.position.y = 2.8;
  elevatorCabin.add(cabHalo);

  for (const dx of [-1.22, 1.22]) {
    for (const dz of [-1.12, 1.12]) {
      const strut = new THREE.Mesh(new THREE.CylinderGeometry(0.05, 0.05, 2.8, 8), brassMat);
      strut.position.set(dx, 1.5, dz);
      elevatorCabin.add(strut);
    }
  }
  // Parede traseira com espelho de latão
  const cabBack = new THREE.Mesh(new THREE.BoxGeometry(2.4, 2.6, 0.08), darkMetalMat);
  cabBack.position.set(0, 1.5, -1.12);
  elevatorCabin.add(cabBack);

  shaftGroup.add(elevatorCabin);
  root.add(shaftGroup);

  // =========================================================================
  // TORRE DA ESCADA HELICOIDAL (LADO OPOSTO AO ELEVADOR)
  // =========================================================================
  const stairGroup = new THREE.Group();
  stairGroup.position.set(STAIR_POS.x, 0, STAIR_POS.z);
  const stairCore = new THREE.Mesh(new THREE.CylinderGeometry(0.32, 0.32, shaftH, 12), brassMat);
  stairCore.position.y = shaftH / 2;
  stairGroup.add(stairCore);

  const totalSteps = 120;
  const stepGeo = new THREE.BoxGeometry(1.55, 0.12, 0.48);
  const stepMesh = new THREE.InstancedMesh(stepGeo, travertineMat, totalSteps);
  const dummy = new THREE.Object3D();
  for (let s = 0; s < totalSteps; s++) {
    const t = s / totalSteps;
    const angle = s * 0.38;
    const y = t * (TOTAL_BUILDING_HEIGHT - 6.4) + 0.3;
    dummy.position.set(Math.cos(angle) * 0.95, y, Math.sin(angle) * 0.95);
    dummy.rotation.set(0, -angle, 0);
    dummy.updateMatrix();
    stepMesh.setMatrixAt(s, dummy.matrix);
  }
  stepMesh.instanceMatrix.needsUpdate = true;
  stairGroup.add(stepMesh);
  root.add(stairGroup);

  scene.add(root);

  const colorIsfet = new THREE.Color(0xd95638);
  const colorMaat = new THREE.Color(0xf6ca64);

  return {
    root,
    elevatorCabin,
    elevatorCounterweight,
    pendulumGroup,
    pendulumRings,
    pendulumCoreMat,
    floorStatusBeacons,
    frontFacadeGroups,
    clickableFloorSlabs,
    updateCore(_dt, elapsed, maatRatio, elevatorY, cutawayProgress, activeFloor, isExploreMode) {
      // Elevador e contrapeso
      elevatorCabin.position.y = elevatorY;
      elevatorCounterweight.position.y = Math.max(1.5, shaftH - elevatorY - 1.5);

      // Pêndulo de Maat: oscila forte sob Isfet, aquieta-se no prumo vertical em Maat Pleno
      const instability = 1 - THREE.MathUtils.clamp(maatRatio, 0, 1);
      const swayAmp = 0.008 + instability * 0.085;
      pendulumGroup.rotation.z = Math.sin(elapsed * (1.2 + instability * 0.8)) * swayAmp;
      pendulumGroup.rotation.x = Math.cos(elapsed * 0.9) * swayAmp * 0.55;

      pendulumRings.forEach((ring, idx) => {
        const speed = (idx % 2 === 0 ? 1 : -1) * (0.35 + (idx % 3) * 0.25);
        ring.rotation.x = elapsed * speed;
        ring.rotation.y = elapsed * speed * 0.7;
      });

      pendulumCoreMat.color.copy(colorIsfet).lerp(colorMaat, maatRatio);
      pendulumCoreMat.emissive.copy(colorIsfet).lerp(colorMaat, maatRatio);
      pendulumCoreMat.emissiveIntensity = 1.15 + Math.sin(elapsed * 2.2) * 0.25 + maatRatio * 0.5;

      // Corte frontal animado: abre fachadas no Modo Corte ou abre suavemente a frente do andar explorado
      for (const [fNum, grp] of frontFacadeGroups.entries()) {
        const openAmount = isExploreMode
          ? fNum === activeFloor
            ? Math.max(cutawayProgress, 0.88)
            : cutawayProgress
          : cutawayProgress;

        // Desliza levemente para cima e escala/oculta com transição limpa
        grp.visible = openAmount < 0.86;
        grp.position.y = openAmount * 1.4;
        grp.scale.set(1, Math.max(0.02, 1 - openAmount * 0.95), 1);
      }
    },
  };
}

function pickSideWallMaterial(
  meta: FloorMetadata,
  ceramic: THREE.Material,
  travertine: THREE.Material,
  concrete: THREE.Material,
  wood: THREE.Material,
  darkMetal: THREE.Material
): THREE.Material {
  switch (meta.footprint.facadeStyle) {
    case 'maat-wave':
    case 'solar-crown':
      return ceramic;
    case 'colonnade':
    case 'scale-bridge':
      return travertine;
    case 'timber-drum':
      return wood;
    case 'mech-louvers':
    case 'meridian-ring':
      return darkMetal;
    default:
      return concrete;
  }
}

function buildSideWalls(
  parent: THREE.Group,
  meta: FloorMetadata,
  wallH: number,
  wallMat: THREE.Material,
  glassMat: THREE.Material,
  brassMat: THREE.Material,
  ceramicMat: THREE.Material,
  travertineMat: THREE.Material
): void {
  const fp = meta.footprint;
  const leftX = fp.offsetX - fp.width / 2;
  const rightX = fp.offsetX + fp.width / 2;

  if (meta.number === 10) {
    // 10º andar é um mirante panorâmico aberto com parapeito de vidro e latão
    for (const sx of [leftX, rightX]) {
      const glass = new THREE.Mesh(new THREE.BoxGeometry(0.14, 1.15, fp.depth), glassMat);
      glass.position.set(sx, 0.58, fp.offsetZ);
      parent.add(glass);

      const rail = new THREE.Mesh(new THREE.BoxGeometry(0.22, 0.1, fp.depth), brassMat);
      rail.position.set(sx, 1.18, fp.offsetZ);
      parent.add(rail);
    }
    return;
  }

  if (meta.footprint.facadeStyle === 'garden-terrace') {
    // 4º andar: terraço lateral envidraçado + pérgola de concreto em balanço
    const leftWall = new THREE.Mesh(new THREE.BoxGeometry(0.45, wallH, fp.depth), wallMat);
    leftWall.position.set(leftX, wallH / 2, fp.offsetZ);
    parent.add(leftWall);

    // Lado direito aberto com guarda-corpo de vidro + vigas da pérgola
    const rightRail = new THREE.Mesh(new THREE.BoxGeometry(0.14, 1.15, fp.depth), glassMat);
    rightRail.position.set(rightX, 0.58, fp.offsetZ);
    parent.add(rightRail);

    for (let i = -3; i <= 3; i++) {
      const beam = new THREE.Mesh(new THREE.BoxGeometry(8.5, 0.28, 0.34), travertineMat);
      beam.position.set(rightX - 4.2, wallH - 0.2, fp.offsetZ + i * 2.8);
      beam.castShadow = true;
      parent.add(beam);
    }
    return;
  }

  if (meta.footprint.facadeStyle === 'meridian-ring') {
    // 8º andar: observatório panorâmico envidraçado + anel meridiano de latão externo!
    for (const sx of [leftX, rightX]) {
      const pane = new THREE.Mesh(new THREE.BoxGeometry(0.16, wallH, fp.depth), glassMat);
      pane.position.set(sx, wallH / 2, fp.offsetZ);
      parent.add(pane);
    }
    const haloRing = new THREE.Mesh(new THREE.TorusGeometry(fp.width * 0.57, 0.22, 12, 48), brassMat);
    haloRing.rotation.x = Math.PI / 2;
    haloRing.position.set(fp.offsetX, wallH * 0.5, fp.offsetZ);
    parent.add(haloRing);
    return;
  }

  if (meta.footprint.facadeStyle === 'prism-diagrid') {
    // 6º andar: janelas diagonais em losango (diagrid óptico)
    for (const sx of [leftX, rightX]) {
      const pane = new THREE.Mesh(new THREE.BoxGeometry(0.16, wallH, fp.depth), glassMat);
      pane.position.set(sx, wallH / 2, fp.offsetZ);
      parent.add(pane);

      for (let z = -fp.depth / 2 + 2; z < fp.depth / 2; z += 4) {
        const strutA = new THREE.Mesh(new THREE.BoxGeometry(0.24, wallH * 1.25, 0.2), brassMat);
        strutA.position.set(sx, wallH / 2, fp.offsetZ + z);
        strutA.rotation.x = 0.42;
        parent.add(strutA);

        const strutB = new THREE.Mesh(new THREE.BoxGeometry(0.24, wallH * 1.25, 0.2), brassMat);
        strutB.position.set(sx, wallH / 2, fp.offsetZ + z);
        strutB.rotation.x = -0.42;
        parent.add(strutB);
      }
    }
    return;
  }

  // Demais andares: paredes arquitetônicas com rasgos de janela generosos
  for (const sx of [leftX, rightX]) {
    const lowWall = new THREE.Mesh(new THREE.BoxGeometry(0.45, 1.25, fp.depth), wallMat);
    lowWall.position.set(sx, 0.625, fp.offsetZ);
    lowWall.receiveShadow = true;
    parent.add(lowWall);

    const upperBeam = new THREE.Mesh(new THREE.BoxGeometry(0.48, 0.9, fp.depth), wallMat);
    upperBeam.position.set(sx, wallH - 0.45, fp.offsetZ);
    parent.add(upperBeam);

    const sideGlass = new THREE.Mesh(new THREE.BoxGeometry(0.14, wallH - 2.1, fp.depth - 1.2), glassMat);
    sideGlass.position.set(sx, 1.25 + (wallH - 2.1) / 2, fp.offsetZ);
    parent.add(sideGlass);

    // Ritmo de brises externos em cerâmica/latão
    const finMat = meta.number % 2 === 0 ? ceramicMat : brassMat;
    for (let z = -fp.depth / 2 + 2.2; z <= fp.depth / 2 - 2.2; z += 3.2) {
      const fin = new THREE.Mesh(new THREE.BoxGeometry(0.55, wallH - 0.6, 0.16), finMat);
      fin.position.set(sx, wallH / 2, fp.offsetZ + z);
      parent.add(fin);
    }
  }
}

/**
 * Fachada frontal exclusiva para cada pavimento (cada andar com linguagem própria!)
 */
function buildFrontFacadeForFloor(
  meta: FloorMetadata,
  wallH: number,
  ceramicMat: THREE.Material,
  travertineMat: THREE.Material,
  concreteMat: THREE.Material,
  brassMat: THREE.Material,
  darkMetalMat: THREE.Material,
  glassMat: THREE.Material,
  woodMat: THREE.Material
): THREE.Group {
  const g = new THREE.Group();
  const fp = meta.footprint;
  const fz = fp.offsetZ + fp.depth / 2;

  switch (meta.footprint.facadeStyle) {
    case 'colonnade': {
      // 1º andar: colunata monumental de travertino + marquise ondulada cerâmica MAAT
      const cols = 6;
      for (let i = 0; i < cols; i++) {
        const t = i / (cols - 1);
        const x = fp.offsetX - fp.width / 2 + 1.6 + t * (fp.width - 3.2);
        if (Math.abs(x) < 2.8) continue; // Vão aberto da entrada principal!
        const col = new THREE.Mesh(new THREE.CylinderGeometry(0.42, 0.48, wallH, 16), travertineMat);
        col.position.set(x, wallH / 2, fz);
        col.castShadow = true;
        g.add(col);
      }
      // Marquise ondulada projetada sobre a entrada
      for (let s = 0; s < 14; s++) {
        const u = s / 13;
        const x = fp.offsetX - fp.width / 2 + u * fp.width;
        const waveZ = Math.sin(u * Math.PI) * 3.1;
        const waveY = Math.sin(u * Math.PI * 2) * 0.35;
        const seg = new THREE.Mesh(new THREE.BoxGeometry(fp.width / 13 + 0.12, 0.32, 3.6 + waveZ * 0.4), ceramicMat);
        seg.position.set(x, wallH - 0.35 + waveY, fz + 1.4 + waveZ * 0.25);
        seg.castShadow = true;
        g.add(seg);
      }
      break;
    }

    case 'maat-wave': {
      // 2º andar: fachada-onda cerâmica branca icônica do MAAT
      const segs = 16;
      for (let i = 0; i < segs; i++) {
        const u = i / (segs - 1);
        const x = fp.offsetX - fp.width / 2 + u * fp.width;
        const bulge = Math.sin(u * Math.PI * 1.5) * 1.45;
        const panel = new THREE.Mesh(new THREE.BoxGeometry(fp.width / segs + 0.14, wallH * 0.46, 0.35), ceramicMat);
        panel.position.set(x, wallH * 0.77, fz + bulge * 0.55);
        panel.rotation.y = Math.cos(u * Math.PI * 1.5) * 0.18;
        panel.castShadow = true;
        g.add(panel);

        const low = new THREE.Mesh(new THREE.BoxGeometry(fp.width / segs + 0.14, 1.05, 0.32), ceramicMat);
        low.position.set(x, 0.52, fz + bulge * 0.35);
        g.add(low);
      }
      const glass = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 1, wallH - 1.2, 0.12), glassMat);
      glass.position.set(fp.offsetX, wallH / 2, fz);
      g.add(glass);
      break;
    }

    case 'brise-soleil': {
      // 3º andar: lâminas verticais monumentais de bronze (Arquivo)
      const count = 13;
      for (let i = 0; i < count; i++) {
        const x = fp.offsetX - fp.width / 2 + 1.1 + (i / (count - 1)) * (fp.width - 2.2);
        const fin = new THREE.Mesh(new THREE.BoxGeometry(0.2, wallH, 0.85), brassMat);
        fin.position.set(x, wallH / 2, fz + 0.2);
        fin.rotation.y = 0.22;
        fin.castShadow = true;
        g.add(fin);
      }
      const glass = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 1, wallH, 0.12), glassMat);
      glass.position.set(fp.offsetX, wallH / 2, fz - 0.1);
      g.add(glass);
      break;
    }

    case 'garden-terrace': {
      // 4º andar: guarda-corpo panorâmico + jardineiras frontais em balanço
      const planter = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 0.8, 0.85, 0.9), concreteMat);
      planter.position.set(fp.offsetX, 0.42, fz + 0.1);
      g.add(planter);

      const rail = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 0.8, 0.55, 0.1), glassMat);
      rail.position.set(fp.offsetX, 1.12, fz + 0.45);
      g.add(rail);
      break;
    }

    case 'mech-louvers': {
      // 5º andar: venezianas industriais horizontais de bronze escuro + engrenagem decorativa
      for (let h = 0.7; h < wallH - 0.4; h += 0.65) {
        const louver = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 1.2, 0.14, 0.52), darkMetalMat);
        louver.position.set(fp.offsetX, h, fz + 0.15);
        louver.rotation.x = 0.35;
        g.add(louver);
      }
      break;
    }

    case 'prism-diagrid': {
      // 6º andar: malha cristalina facetada em losangos de latão e vidro
      const glass = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 0.6, wallH, 0.14), glassMat);
      glass.position.set(fp.offsetX, wallH / 2, fz);
      g.add(glass);
      for (let i = -2; i <= 2; i++) {
        const x = fp.offsetX + i * 4.2;
        const d1 = new THREE.Mesh(new THREE.BoxGeometry(0.18, wallH * 1.2, 0.26), brassMat);
        d1.position.set(x, wallH / 2, fz + 0.12);
        d1.rotation.z = 0.52;
        g.add(d1);
        const d2 = new THREE.Mesh(new THREE.BoxGeometry(0.18, wallH * 1.2, 0.26), brassMat);
        d2.position.set(x, wallH / 2, fz + 0.12);
        d2.rotation.z = -0.52;
        g.add(d2);
      }
      break;
    }

    case 'timber-drum': {
      // 7º andar: costelas acústicas curvas em nogueira quente
      const ribs = 15;
      for (let i = 0; i < ribs; i++) {
        const u = i / (ribs - 1);
        const x = fp.offsetX - fp.width / 2 + 0.8 + u * (fp.width - 1.6);
        const curveZ = Math.sin(u * Math.PI) * 1.1;
        const rib = new THREE.Mesh(new THREE.BoxGeometry(0.28, wallH, 0.65), woodMat);
        rib.position.set(x, wallH / 2, fz + curveZ);
        g.add(rib);
      }
      const glass = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 1, wallH, 0.12), glassMat);
      glass.position.set(fp.offsetX, wallH / 2, fz);
      g.add(glass);
      break;
    }

    case 'meridian-ring': {
      // 8º andar: vidro panorâmico total com montantes finos dourados
      const glass = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 0.8, wallH, 0.14), glassMat);
      glass.position.set(fp.offsetX, wallH / 2, fz);
      g.add(glass);
      for (let i = -3; i <= 3; i++) {
        const mullion = new THREE.Mesh(new THREE.BoxGeometry(0.12, wallH, 0.24), brassMat);
        mullion.position.set(fp.offsetX + i * 3.3, wallH / 2, fz + 0.08);
        g.add(mullion);
      }
      break;
    }

    case 'scale-bridge': {
      // 9º andar: portal dividido com vão dramático central + 2 pilares de travertino
      for (const side of [-1, 1]) {
        const pylon = new THREE.Mesh(new THREE.BoxGeometry(4.2, wallH, 0.75), travertineMat);
        pylon.position.set(fp.offsetX + side * (fp.width / 2 - 2.3), wallH / 2, fz);
        pylon.castShadow = true;
        g.add(pylon);
      }
      const topLintel = new THREE.Mesh(new THREE.BoxGeometry(fp.width, 0.9, 0.8), brassMat);
      topLintel.position.set(fp.offsetX, wallH - 0.45, fz);
      g.add(topLintel);
      const centerGlass = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 8.6, wallH - 1, 0.14), glassMat);
      centerGlass.position.set(fp.offsetX, (wallH - 1) / 2, fz);
      g.add(centerGlass);
      break;
    }

    case 'solar-crown': {
      // 10º andar: parapeito baixo de vidro panorâmico para o horizonte
      const railGlass = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 0.6, 1.1, 0.12), glassMat);
      railGlass.position.set(fp.offsetX, 0.55, fz);
      g.add(railGlass);
      const railTop = new THREE.Mesh(new THREE.BoxGeometry(fp.width - 0.5, 0.12, 0.22), brassMat);
      railTop.position.set(fp.offsetX, 1.14, fz);
      g.add(railTop);
      break;
    }
  }

  return g;
}

/**
 * Cobertura monumental em onda cerâmica branca que coroa o 10º andar
 */
function buildSolarCrownCanopy(
  root: THREE.Group,
  ceramicMat: THREE.Material,
  brassMat: THREE.Material
): void {
  const crownGroup = new THREE.Group();
  const baseY = TOTAL_BUILDING_HEIGHT - 0.3;

  // 4 pilares esculturais inclinados sustentando a onda cerâmica
  const pillarCoords: [number, number][] = [
    [-9.2, -7.2],
    [9.2, -7.2],
    [-9.2, 7.6],
    [9.2, 7.6],
  ];
  for (const [px, pz] of pillarCoords) {
    const p = new THREE.Mesh(new THREE.CylinderGeometry(0.28, 0.42, 6.3, 12), brassMat);
    p.position.set(px, baseY - 3.1, pz);
    p.rotation.z = px > 0 ? 0.08 : -0.08;
    p.castShadow = true;
    crownGroup.add(p);
  }

  // Onda cerâmica paramétrica de 20 segmentos formando a assinatura de silhueta do topo
  const segs = 20;
  const spanX = 25.5;
  for (let i = 0; i < segs; i++) {
    const u = i / (segs - 1);
    const x = -spanX / 2 + u * spanX;
    // Arco em asa de gaivota / pena de Maat
    const archY = Math.sin(u * Math.PI) * 2.6 + Math.cos(u * Math.PI * 2) * 0.55;
    const tilt = Math.cos(u * Math.PI) * 0.22;

    // Deixa uma abertura elíptica luminosa no centro para o Farol Solar passar!
    const distCenter = Math.abs(u - 0.5);
    const depth = distCenter < 0.12 ? 5.0 : 19.5;
    if (distCenter < 0.12) {
      for (const sideZ of [-6.8, 7.4]) {
        const wing = new THREE.Mesh(new THREE.BoxGeometry(spanX / segs + 0.18, 0.45, depth), ceramicMat);
        wing.position.set(x, baseY + archY, sideZ);
        wing.rotation.z = tilt;
        wing.castShadow = true;
        crownGroup.add(wing);
      }
    } else {
      const slat = new THREE.Mesh(new THREE.BoxGeometry(spanX / segs + 0.18, 0.45, depth), ceramicMat);
      slat.position.set(x, baseY + archY, 0.3);
      slat.rotation.z = tilt;
      slat.castShadow = true;
      crownGroup.add(slat);
    }
  }

  // Halo dourado emoldurando o óculo celeste da cobertura
  const oculusHalo = new THREE.Mesh(new THREE.TorusGeometry(3.3, 0.16, 14, 42), brassMat);
  oculusHalo.rotation.x = Math.PI / 2;
  oculusHalo.position.set(0, baseY + 2.15, 0.3);
  crownGroup.add(oculusHalo);

  root.add(crownGroup);
}
