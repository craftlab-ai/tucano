import * as THREE from 'three';
import { MaatAudioEngine } from '../audio';
import { ProceduralTextureSet } from '../textures';
import { FloorInstance } from '../types';

export interface FloorBuildContext {
  textures: ProceduralTextureSet;
  audio: MaatAudioEngine;
  onFloorSolved: (floorNumber: number) => void;
  onToast: (message: string, tone?: 'gold' | 'info' | 'warn') => void;
  getSolvedLowerCount: () => number;
  onVictoryTriggered: () => void;
}

/**
 * Cria a relíquia coletável "Pena de Maat" (escultura dourada flutuante em 3D)
 */
export function createFeatherRelic(localPos: THREE.Vector3): THREE.Group {
  const g = new THREE.Group();
  g.position.copy(localPos);

  const goldMat = new THREE.MeshStandardMaterial({
    color: 0xffdc7a,
    emissive: 0xe6a632,
    emissiveIntensity: 0.95,
    roughness: 0.18,
    metalness: 0.88,
  });

  // Haste central da pena
  const shaft = new THREE.Mesh(new THREE.CylinderGeometry(0.03, 0.05, 1.35, 8), goldMat);
  shaft.rotation.z = 0.12;
  g.add(shaft);

  // Pluma escultural alongada
  const plume = new THREE.Mesh(new THREE.ConeGeometry(0.28, 1.05, 6), goldMat);
  plume.scale.set(1.0, 1.0, 0.25);
  plume.position.set(0.04, 0.2, 0);
  plume.rotation.z = 0.12;
  g.add(plume);

  // Anel orbital delicado
  const ring = new THREE.Mesh(
    new THREE.TorusGeometry(0.55, 0.025, 8, 24),
    new THREE.MeshStandardMaterial({
      color: 0xfff0b8,
      emissive: 0xf4bd4e,
      emissiveIntensity: 1.2,
      roughness: 0.2,
    })
  );
  ring.rotation.x = Math.PI * 0.35;
  g.add(ring);

  return g;
}

/**
 * Cria um pedestal interativo padronizado de latão e pedra com anel luminoso no piso
 */
export function createInteractivePedestal(
  x: number,
  z: number,
  accentHex = 0xe6b44c
): { group: THREE.Group; ringMat: THREE.MeshStandardMaterial; capMat: THREE.MeshStandardMaterial } {
  const group = new THREE.Group();
  group.position.set(x, 0, z);

  const base = new THREE.Mesh(
    new THREE.CylinderGeometry(0.52, 0.64, 1.05, 12),
    new THREE.MeshStandardMaterial({ color: 0x262a34, roughness: 0.45, metalness: 0.65 })
  );
  base.position.y = 0.525;
  base.castShadow = true;
  base.receiveShadow = true;
  group.add(base);

  const capMat = new THREE.MeshStandardMaterial({
    color: accentHex,
    emissive: accentHex,
    emissiveIntensity: 0.45,
    roughness: 0.25,
    metalness: 0.8,
  });
  const cap = new THREE.Mesh(new THREE.CylinderGeometry(0.42, 0.48, 0.12, 12), capMat);
  cap.position.y = 1.1;
  group.add(cap);

  const ringMat = new THREE.MeshStandardMaterial({
    color: accentHex,
    emissive: accentHex,
    emissiveIntensity: 0.85,
    roughness: 0.2,
  });
  const floorRing = new THREE.Mesh(new THREE.TorusGeometry(0.88, 0.04, 8, 28), ringMat);
  floorRing.rotation.x = Math.PI / 2;
  floorRing.position.y = 0.05;
  group.add(floorRing);

  return { group, ringMat, capMat };
}

export function addFloorAmbientLights(
  root: THREE.Group,
  colorHex: number,
  offsetX: number,
  offsetZ: number,
  height: number
): THREE.PointLight[] {
  // Luminárias arquitetônicas emissivas no teto (custo zero de shader light, dão leitura clara em todos os 10 andares!)
  const coveMat = new THREE.MeshBasicMaterial({
    color: colorHex,
  });
  for (const dx of [-5.2, 5.2]) {
    const strip = new THREE.Mesh(new THREE.BoxGeometry(5.8, 0.09, 0.35), coveMat);
    strip.position.set(offsetX + dx, height - 0.62, offsetZ + 2.4);
    root.add(strip);
  }
  return [];
}

export function animateRelic(floor: FloorInstance, elapsed: number): void {
  if (floor.relicMesh && !floor.relicCollected) {
    floor.relicMesh.rotation.y = elapsed * 1.45;
    floor.relicMesh.position.y = floor.relicPos.y + Math.sin(elapsed * 2.4 + floor.meta.number) * 0.18;
  }
}
