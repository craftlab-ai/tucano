import * as THREE from 'three';

export type CameraMode = 'title' | 'explore' | 'diorama';

export interface FloorFootprint {
  width: number;
  depth: number;
  offsetX: number;
  offsetZ: number;
  y: number;
  height: number;
  accentColor: number;
  ambientHex: number;
  facadeStyle:
    | 'colonnade'
    | 'maat-wave'
    | 'brise-soleil'
    | 'garden-terrace'
    | 'mech-louvers'
    | 'prism-diagrid'
    | 'timber-drum'
    | 'meridian-ring'
    | 'scale-bridge'
    | 'solar-crown';
}

export interface FloorMetadata {
  number: number; // 1..10
  code: string; // '01'..'10'
  name: string;
  subtitle: string;
  themeTag: string;
  objective: string;
  completedText: string;
  footprint: FloorFootprint;
}

export interface Interactable {
  id: string;
  floor: number;
  mesh: THREE.Object3D;
  position: THREE.Vector3;
  radius: number;
  getLabel: () => string;
  isAvailable?: () => boolean;
  onInteract: () => void;
  highlightMeshes?: THREE.Mesh[];
}

export interface BoxObstacle {
  minX: number;
  maxX: number;
  minZ: number;
  maxZ: number;
}

export interface FloorInstance {
  meta: FloorMetadata;
  root: THREE.Group;
  frontFacade: THREE.Group;
  interactables: Interactable[];
  obstacles: BoxObstacle[];
  relicMesh: THREE.Group | null;
  relicPos: THREE.Vector3;
  relicCollected: boolean;
  isSolved: () => boolean;
  getProgressText: () => string;
  update: (dt: number, elapsed: number, maatRatio: number) => void;
  setSolvedVisual?: () => void;
  floorLights: THREE.PointLight[];
}

export const FLOOR_HEIGHT_DEFAULT = 5.2;

export const FLOORS_META: FloorMetadata[] = [
  {
    number: 1,
    code: '01',
    name: 'Átrio da Soleira',
    subtitle: 'Lobby Monumental & Relógio Solar',
    themeTag: 'Recepção • Água & Travertino',
    objective: 'Alinhe o ponteiro de latão do Relógio Solar central com o eixo dourado do espelho d\'água.',
    completedText: 'O Relógio Solar ressoa em harmonia com o espelho d\'água.',
    footprint: {
      width: 26,
      depth: 21,
      offsetX: 0,
      offsetZ: 0,
      y: 0,
      height: 6.4,
      accentColor: 0xd9a84e,
      ambientHex: 0xffe4b5,
      facadeStyle: 'colonnade',
    },
  },
  {
    number: 2,
    code: '02',
    name: 'Galeria MAAT',
    subtitle: 'Salão dos Azulejos Ondulados',
    themeTag: 'Museu • Cerâmica & Escultura',
    objective: 'Gire as 3 esculturas cinéticas até todas apontarem para o eixo central da galeria.',
    completedText: 'As três esculturas cinéticas formam um arco perfeito de luz.',
    footprint: {
      width: 24.5,
      depth: 20,
      offsetX: -1.4,
      offsetZ: 0.4,
      y: 6.4,
      height: 5.2,
      accentColor: 0xe8e4dc,
      ambientHex: 0xf4f0e8,
      facadeStyle: 'maat-wave',
    },
  },
  {
    number: 3,
    code: '03',
    name: 'Arquivo dos Pesos',
    subtitle: 'Cartório de Latão & Contrapesos',
    themeTag: 'Memória • Obsidiana & Bronze',
    objective: 'Equilibre a Balança de Maat colocando exatamente 7 kg no prato direito usando os pesos do arquivo.',
    completedText: 'A Balança do Arquivo nivelou perfeitamente em 7 kg contra 7 kg.',
    footprint: {
      width: 22.5,
      depth: 19.5,
      offsetX: 1.2,
      offsetZ: -0.3,
      y: 11.6,
      height: 5.2,
      accentColor: 0xc98a3c,
      ambientHex: 0xffd299,
      facadeStyle: 'brise-soleil',
    },
  },
  {
    number: 4,
    code: '04',
    name: 'Jardim Suspenso',
    subtitle: 'Terraço de Papiro & Canais Solares',
    themeTag: 'Botânica • Concreto & Água',
    objective: 'Abra as 3 comportas hidráulicas do terraço em balanço para irrigar os canais de papiro.',
    completedText: 'Os canais dourados fluem pelo terraço e a vegetação desperta.',
    footprint: {
      width: 28,
      depth: 22,
      offsetX: 1.8,
      offsetZ: 1.2,
      y: 16.8,
      height: 5.6,
      accentColor: 0x38b29b,
      ambientHex: 0xcbf5e5,
      facadeStyle: 'garden-terrace',
    },
  },
  {
    number: 5,
    code: '05',
    name: 'Câmara das Engrenagens',
    subtitle: 'Coração Mecânico & Hidráulico',
    themeTag: 'Máquina • Latão & Vapor',
    objective: 'Sincronize os 3 volantes de fase para destravar a turbina central do edifício.',
    completedText: 'As engrenagens monumentais giram em cadência exata.',
    footprint: {
      width: 21.5,
      depth: 19,
      offsetX: -0.8,
      offsetZ: -0.4,
      y: 22.4,
      height: 5.2,
      accentColor: 0x45c4b0,
      ambientHex: 0x9debe0,
      facadeStyle: 'mech-louvers',
    },
  },
  {
    number: 6,
    code: '06',
    name: 'Laboratório de Prismas',
    subtitle: 'Sala de Óptica & Feixes Solares',
    themeTag: 'Óptica • Cristal & Reflexão',
    objective: 'Gire os 3 prismas de cristal para conduzir o feixe solar do emissor até o receptor.',
    completedText: 'O feixe solar atravessa os três prismas e energiza o receptor.',
    footprint: {
      width: 23.5,
      depth: 20,
      offsetX: -1.2,
      offsetZ: 0.5,
      y: 27.6,
      height: 5.2,
      accentColor: 0x67d5f7,
      ambientHex: 0xd0f1ff,
      facadeStyle: 'prism-diagrid',
    },
  },
  {
    number: 7,
    code: '07',
    name: 'Anfiteatro do Silêncio',
    subtitle: 'Auditório Acústico em Madeira',
    themeTag: 'Som • Acústica & Ressonância',
    objective: 'Ouça o pulso no Púlpito Mestre e toque os 4 monólitos na ordem harmônica correta.',
    completedText: 'O acorde de quatro notas ecoa em sintonia por todo o anfiteatro.',
    footprint: {
      width: 24.5,
      depth: 20.5,
      offsetX: 1.3,
      offsetZ: 0.3,
      y: 32.8,
      height: 5.4,
      accentColor: 0xd6935a,
      ambientHex: 0xffd7b5,
      facadeStyle: 'timber-drum',
    },
  },
  {
    number: 8,
    code: '08',
    name: 'Observatório Cartográfico',
    subtitle: 'Salão do Astrolábio Celeste',
    themeTag: 'Cosmos • Vidro & Latão',
    objective: 'Opere os 3 consoles perimetrais para alinhar os anéis do astrolábio no meridiano dourado.',
    completedText: 'Os três anéis celestes travaram no meridiano de Maat.',
    footprint: {
      width: 23,
      depth: 20.5,
      offsetX: -0.6,
      offsetZ: 0,
      y: 38.2,
      height: 5.2,
      accentColor: 0x7aa7ff,
      ambientHex: 0xdbe6ff,
      facadeStyle: 'meridian-ring',
    },
  },
  {
    number: 9,
    code: '09',
    name: 'Câmara da Balança',
    subtitle: 'Ponte de Vidro & Pêndulo Abissal',
    themeTag: 'Abismo • Simetria & Tensão',
    objective: 'Ative os 4 estabilizadores da ponte alternando rigorosamente entre a ala Oeste e a ala Leste.',
    completedText: 'O pêndulo central estabilizou sobre a ponte suspensa.',
    footprint: {
      width: 24.5,
      depth: 19.5,
      offsetX: 0,
      offsetZ: 0,
      y: 43.4,
      height: 5.8,
      accentColor: 0xe5b85c,
      ambientHex: 0xffe9bd,
      facadeStyle: 'scale-bridge',
    },
  },
  {
    number: 10,
    code: '10',
    name: 'Coroa Solar',
    subtitle: 'Cobertura Ondulada & Farol de Maat',
    themeTag: 'Ápice • Céu & Aurora',
    objective: 'Com os 9 andares inferiores equilibrados, ative o Altar da Pena de Maat para acender o Farol.',
    completedText: 'O Farol da Pena de Maat coroa o edifício em plena aurora dourada!',
    footprint: {
      width: 23,
      depth: 20.5,
      offsetX: 0,
      offsetZ: 0.3,
      y: 49.2,
      height: 6.4,
      accentColor: 0xffd166,
      ambientHex: 0xfff1cc,
      facadeStyle: 'solar-crown',
    },
  },
];

export const TOTAL_BUILDING_HEIGHT = 55.6;
export const ELEVATOR_POS = { x: -8.2, z: -6.4 };
export const STAIR_POS = { x: 8.2, z: -6.4 };
export const ATRIUM_CENTER = { x: 0, z: -2.0 };
export const ATRIUM_RADIUS = 2.65;
