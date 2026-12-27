import * as THREE from 'three';
import { MaatAudioEngine } from './audio';
import {
  ATRIUM_CENTER,
  ATRIUM_RADIUS,
  ELEVATOR_POS,
  FLOORS_META,
  FloorInstance,
  STAIR_POS,
} from './types';

export class ArchitectPlayer {
  public readonly group: THREE.Group;
  public readonly position: THREE.Vector3;
  public yaw = Math.PI; // Olhando para o fundo/centro do prédio (-Z)
  public currentFloor = 1;
  public velocityY = 0;
  public isGrounded = true;
  public isRidingElevator = false;

  private bodyMesh: THREE.Group;
  private haloRing: THREE.Mesh;
  private leftLeg: THREE.Mesh;
  private rightLeg: THREE.Mesh;
  private walkPhase = 0;
  private stepTimer = 0;

  // Estado do elevador
  private elevStartY = 0;
  private elevTargetY = 0;
  private elevTargetFloor = 1;
  private elevProgress = 1;
  private elevDuration = 1;
  private onArriveCallback: ((floor: number) => void) | null = null;

  constructor(scene: THREE.Scene) {
    this.group = new THREE.Group();
    this.group.name = 'ArchitectGuardian';

    this.bodyMesh = new THREE.Group();

    const cloakMat = new THREE.MeshStandardMaterial({
      color: 0xf1ebe0,
      roughness: 0.55,
      metalness: 0.08,
    });
    const tunicMat = new THREE.MeshStandardMaterial({
      color: 0x1d222e,
      roughness: 0.45,
      metalness: 0.25,
    });
    const brassMat = new THREE.MeshStandardMaterial({
      color: 0xe6be68,
      emissive: 0x6b4b12,
      emissiveIntensity: 0.35,
      roughness: 0.24,
      metalness: 0.88,
    });

    // Pernas estilizadas
    const legGeo = new THREE.CapsuleGeometry(0.11, 0.45, 6, 8);
    this.leftLeg = new THREE.Mesh(legGeo, tunicMat);
    this.leftLeg.position.set(-0.15, 0.38, 0);
    this.leftLeg.castShadow = true;
    this.bodyMesh.add(this.leftLeg);

    this.rightLeg = new THREE.Mesh(legGeo, tunicMat);
    this.rightLeg.position.set(0.15, 0.38, 0);
    this.rightLeg.castShadow = true;
    this.bodyMesh.add(this.rightLeg);

    // Manto arquitetônico marfim escultural
    const cloak = new THREE.Mesh(new THREE.CylinderGeometry(0.24, 0.42, 1.02, 12), cloakMat);
    cloak.position.y = 1.02;
    cloak.castShadow = true;
    this.bodyMesh.add(cloak);

    // Gola dourada de latão (insígnia de Maat)
    const collar = new THREE.Mesh(new THREE.TorusGeometry(0.27, 0.045, 8, 20), brassMat);
    collar.rotation.x = Math.PI / 2;
    collar.position.y = 1.48;
    this.bodyMesh.add(collar);

    // Cabeça escultural minimalista
    const head = new THREE.Mesh(new THREE.SphereGeometry(0.21, 16, 16), tunicMat);
    head.position.y = 1.74;
    head.castShadow = true;
    this.bodyMesh.add(head);

    // Visor dourado sutil indicando direção do olhar
    const visor = new THREE.Mesh(new THREE.BoxGeometry(0.26, 0.07, 0.14), brassMat);
    visor.position.set(0, 1.75, 0.15);
    this.bodyMesh.add(visor);

    // Halo-bússola dourado flutuando atrás da cabeça
    this.haloRing = new THREE.Mesh(
      new THREE.TorusGeometry(0.32, 0.024, 8, 24),
      new THREE.MeshStandardMaterial({
        color: 0xffdf80,
        emissive: 0xe8ad38,
        emissiveIntensity: 1.1,
        roughness: 0.2,
      })
    );
    this.haloRing.position.set(0, 1.78, -0.18);
    this.bodyMesh.add(this.haloRing);

    this.group.add(this.bodyMesh);
    this.position = this.group.position;
    this.position.set(0, 0, 7.2);
    scene.add(this.group);
  }

  public setVisibleForFirstPerson(isFirstPerson: boolean): void {
    this.bodyMesh.visible = !isFirstPerson;
  }

  public startElevatorRide(targetFloor: number, onArrive: (floor: number) => void): void {
    const clamped = Math.max(1, Math.min(10, targetFloor));
    const targetMeta = FLOORS_META[clamped - 1];
    this.isRidingElevator = true;
    this.elevStartY = this.position.y;
    this.elevTargetY = targetMeta.footprint.y;
    this.elevTargetFloor = clamped;
    this.elevProgress = 0;
    const floorDist = Math.abs(clamped - this.currentFloor);
    this.elevDuration = Math.max(0.55, Math.min(2.2, 0.45 + floorDist * 0.24));
    this.onArriveCallback = onArrive;
    // Posiciona o avatar dentro da cabine panorâmica de vidro
    this.position.x = ELEVATOR_POS.x;
    this.position.z = ELEVATOR_POS.z;
    this.velocityY = 0;
    this.isGrounded = true;
  }

  public teleportToFloor(floorNumber: number): void {
    const clamped = Math.max(1, Math.min(10, floorNumber));
    const meta = FLOORS_META[clamped - 1];
    this.currentFloor = clamped;
    this.isRidingElevator = false;
    if (clamped === 1) {
      // No 1º andar, posiciona na nave frontal de frente para o Relógio Solar
      this.position.set(0, meta.footprint.y, 7.4);
      this.yaw = Math.PI;
    } else if (clamped === 10) {
      this.position.set(0, meta.footprint.y, 7.6);
      this.yaw = Math.PI;
    } else {
      // Nos demais andares, posiciona no hall panorâmico frontal olhando para o salão
      this.position.set(meta.footprint.offsetX, meta.footprint.y, meta.footprint.offsetZ + meta.footprint.depth / 2 - 2.3);
      this.yaw = Math.PI;
    }
    this.group.rotation.y = this.yaw;
    this.velocityY = 0;
    this.isGrounded = true;
  }

  public update(
    dt: number,
    elapsed: number,
    keys: Set<string>,
    cameraYaw: number,
    floorInstance: FloorInstance,
    canMove: boolean,
    audio: MaatAudioEngine
  ): void {
    this.haloRing.rotation.z = elapsed * 1.1;

    if (this.isRidingElevator) {
      this.elevProgress = Math.min(1, this.elevProgress + dt / this.elevDuration);
      // Curva smoothstep suave para aceleração e desaceleração do elevador
      const ease = this.elevProgress * this.elevProgress * (3 - 2 * this.elevProgress);
      this.position.y = THREE.MathUtils.lerp(this.elevStartY, this.elevTargetY, ease);
      this.position.x = ELEVATOR_POS.x;
      this.position.z = ELEVATOR_POS.z;
      this.group.rotation.y = 0; // Olhando para fora do vidro panorâmico!

      if (this.elevProgress >= 1) {
        this.isRidingElevator = false;
        this.currentFloor = this.elevTargetFloor;
        this.position.y = this.elevTargetY;
        // Sai da cabine para o hall do pavimento
        this.position.set(ELEVATOR_POS.x + 1.1, this.elevTargetY, ELEVATOR_POS.z + 2.95);
        this.onArriveCallback?.(this.currentFloor);
      }
      return;
    }

    const meta = floorInstance.meta;
    const fp = meta.footprint;
    const floorY = fp.y;

    let moveForward = 0;
    let moveRight = 0;
    if (canMove) {
      if (keys.has('KeyW') || keys.has('ArrowUp')) moveForward += 1;
      if (keys.has('KeyS') || keys.has('ArrowDown')) moveForward -= 1;
      if (keys.has('KeyD') || keys.has('ArrowRight')) moveRight += 1;
      if (keys.has('KeyA') || keys.has('ArrowLeft')) moveRight -= 1;
    }

    const isMoving = moveForward !== 0 || moveRight !== 0;
    const isSprinting = keys.has('ShiftLeft') || keys.has('ShiftRight');
    const speed = isSprinting ? 8.6 : 5.4;

    if (isMoving) {
      // Vetor frontal projetado no plano XZ a partir do cameraYaw
      const forwardX = -Math.sin(cameraYaw);
      const forwardZ = -Math.cos(cameraYaw);
      const rightX = Math.cos(cameraYaw);
      const rightZ = -Math.sin(cameraYaw);

      let dx = forwardX * moveForward + rightX * moveRight;
      let dz = forwardZ * moveForward + rightZ * moveRight;
      const len = Math.hypot(dx, dz) || 1;
      dx /= len;
      dz /= len;

      const nextX = this.position.x + dx * speed * dt;
      const nextZ = this.position.z + dz * speed * dt;

      // Resolve X e Z separadamente para deslizar suavemente em paredes e obstáculos
      if (this.isPointWalkable(nextX, this.position.z, floorInstance)) {
        this.position.x = nextX;
      }
      if (this.isPointWalkable(this.position.x, nextZ, floorInstance)) {
        this.position.z = nextZ;
      }

      // Rotaciona o avatar na direção do movimento
      const targetYaw = Math.atan2(dx, dz);
      let diff = targetYaw - this.yaw;
      while (diff > Math.PI) diff -= Math.PI * 2;
      while (diff < -Math.PI) diff += Math.PI * 2;
      this.yaw += diff * Math.min(1, dt * 12);
      this.group.rotation.y = this.yaw;

      // Animação de passo + áudio procedural
      this.walkPhase += dt * (isSprinting ? 14 : 9.5);
      this.leftLeg.rotation.x = Math.sin(this.walkPhase) * 0.55;
      this.rightLeg.rotation.x = -Math.sin(this.walkPhase) * 0.55;
      this.bodyMesh.position.y = Math.abs(Math.sin(this.walkPhase)) * 0.08;

      this.stepTimer += dt;
      const stepInterval = isSprinting ? 0.28 : 0.42;
      if (this.isGrounded && this.stepTimer >= stepInterval) {
        this.stepTimer = 0;
        const surf = this.currentFloor === 7 ? 'wood' : this.currentFloor === 5 ? 'metal' : 'stone';
        audio.playFootstep(surf);
      }
    } else {
      this.leftLeg.rotation.x = THREE.MathUtils.lerp(this.leftLeg.rotation.x, 0, Math.min(1, dt * 10));
      this.rightLeg.rotation.x = THREE.MathUtils.lerp(this.rightLeg.rotation.x, 0, Math.min(1, dt * 10));
      this.bodyMesh.position.y = Math.sin(elapsed * 2.2) * 0.025;
    }

    // Pulo e gravidade
    if (canMove && keys.has('Space') && this.isGrounded) {
      this.velocityY = 6.2;
      this.isGrounded = false;
    }
    this.velocityY -= 16.5 * dt;
    this.position.y += this.velocityY * dt;
    if (this.position.y <= floorY) {
      this.position.y = floorY;
      this.velocityY = 0;
      this.isGrounded = true;
    }
  }

  private isPointWalkable(x: number, z: number, floor: FloorInstance): boolean {
    const fp = floor.meta.footprint;
    const margin = 0.85;
    const minX = fp.offsetX - fp.width / 2 + margin;
    const maxX = fp.offsetX + fp.width / 2 - margin;
    const minZ = fp.offsetZ - fp.depth / 2 + margin;
    const maxZ = fp.offsetZ + fp.depth / 2 - margin;

    if (x < minX || x > maxX || z < minZ || z > maxZ) return false;

    // Guarda-corpo do poço do Átrio Central nos andares 2 a 9
    if (floor.meta.number >= 2 && floor.meta.number <= 9) {
      const distAtrium = Math.hypot(x - ATRIUM_CENTER.x, z - ATRIUM_CENTER.z);
      if (distAtrium < ATRIUM_RADIUS + 0.55) return false;
    }

    // Poço do elevador e escada helicoidal
    if (Math.abs(x - ELEVATOR_POS.x) < 1.65 && Math.abs(z - ELEVATOR_POS.z) < 1.55) return false;
    if (Math.hypot(x - STAIR_POS.x, z - STAIR_POS.z) < 1.65) return false;

    // Obstáculos específicos do andar
    for (const obs of floor.obstacles) {
      if (x > obs.minX - 0.35 && x < obs.maxX + 0.35 && z > obs.minZ - 0.35 && z < obs.maxZ + 0.35) {
        return false;
      }
    }
    return true;
  }
}
