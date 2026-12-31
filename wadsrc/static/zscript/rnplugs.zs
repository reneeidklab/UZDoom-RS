// SPDX-License-Identifier: GPL-3.0-or-later
// RNPlugs run in declaration order. AfterMove unwinds in reverse order.
class RNPlug : Object play
{
	virtual void InitDefaults() {}
	virtual void Start() {}
	virtual void Prepare(PlayerPawn pawn) {}
	virtual void BeforeMove(PlayerPawn pawn) {}
	virtual void AfterMove(PlayerPawn pawn) {}
	virtual int MovementPriority() { return 0; }
	// Drivers implement both hooks. No native movement is invoked here.
	virtual void DriveMovement(PlayerPawn pawn) {}
	virtual void DriveCrouch(PlayerPawn pawn, bool frozen) {}
	virtual void Camera(PlayerPawn pawn) {}
	virtual void ResetCamera(PlayerPawn pawn) {}
}

class RNSourceMovement : RNPlug
{
	double WalkScale, SprintScale, CrouchScale;
	double StaminaMax, SprintDrain, StaminaRegen, RegenDelay, StaminaResume;
	double SlideMinSpeed, SlideImpulse, SlideDuration, SlideDrag;
	double AirAcceleration, AirWishSpeed;
	double GroundSpeed, GroundAcceleration, GroundFriction, MoveInputScale;
	double JumpSpeed, SwimJumpSpeed, FlyJumpSpeed, VerticalSpeedScale;
	int SprintButton;
	bool MovementEnabled, EnableSprint, EnableStamina, EnableSlide, EnableBhop;

	double Stamina, DelayLeft, SlideLeft;
	bool WasCrouching, Exhausted;
	bool ShowStaminaBar;
	double StaminaBarWidth, StaminaBarHeight, StaminaBarOffset;
	double StaminaRingRadius, StaminaRingThickness, StaminaRingStartAngle;
	color StaminaBarFill, StaminaBarLow, StaminaBarBack;
	bool IsFallback;
	bool CameraEnabled, CameraActive;
	double CameraResponse, CameraCrouchResponse, CameraFrequency;
	double CameraWalkBob, CameraRunBob, CameraStrafeRoll;
	double CameraSlideRoll, CameraSlideDrop;
	double CameraVaultLift, CameraVaultPitch, CameraVaultDuration;
	double CameraCrouch, CameraRoll, CameraPitch, CameraPhase, CameraVaultTime, CameraAmplitude, CameraSlide;
	int LastVaultSerial;

	override int MovementPriority() { return MovementEnabled ? 2 : 0; }

	override void InitDefaults()
	{
		WalkScale = 1.; SprintScale = 1.6; CrouchScale = 1.;
		StaminaMax = 100.; SprintDrain = 20.; StaminaRegen = 15.; RegenDelay = 0.7; StaminaResume = 20.;
		SlideMinSpeed = 6.; SlideImpulse = 3.; SlideDuration = 0.65; SlideDrag = 0.98;
		AirAcceleration = 1.; AirWishSpeed = 4.;
		GroundSpeed = 8.; GroundAcceleration = 10.; GroundFriction = 4.; MoveInputScale = 6400.;
		JumpSpeed = 8.; SwimJumpSpeed = 4.; FlyJumpSpeed = 3.; VerticalSpeedScale = 1.;
		ShowStaminaBar = true;
		StaminaBarWidth = 100.; StaminaBarHeight = 5.; StaminaBarOffset = 24.;
		StaminaRingRadius = 12.; StaminaRingThickness = 1.25; StaminaRingStartAngle = -90.;
		StaminaBarFill = Color(90, 210, 180); StaminaBarLow = Color(230, 85, 60);
		StaminaBarBack = Color(22, 25, 30);
		SprintButton = BT_USER1;
		MovementEnabled = true;
		EnableSprint = true; EnableStamina = true; EnableSlide = true; EnableBhop = true;
		CameraEnabled = true;
		CameraResponse = 10.; CameraCrouchResponse = 14.; CameraFrequency = 1.8;
		CameraWalkBob = 0.3; CameraRunBob = 0.7; CameraStrafeRoll = 2.;
		CameraSlideRoll = 3.; CameraSlideDrop = 2.;
		CameraVaultLift = 1.5; CameraVaultPitch = 3.; CameraVaultDuration = 0.35;
	}

	override void Start()
	{
		Stamina = max(0., StaminaMax);
	}

	override void Prepare(PlayerPawn pawn)
	{
		if (!IsFallback && pawn.RNGetMovementDriver() != self) return;
		let p = pawn.player;
		UserCmd cmd = p.cmd;
		double dt = 1. / TICRATE;
		bool ground = pawn.Pos.Z <= pawn.floorz || pawn.bOnMobj;
		bool crouch = (cmd.buttons & BT_CROUCH) != 0;
		bool sprint = EnableSprint && (cmd.buttons & SprintButton) != 0
			&& cmd.forwardmove > 0 && !crouch && (!EnableStamina || (Stamina > 0. && !Exhausted));

		if (EnableStamina)
		{
			Stamina = clamp(Stamina, 0., max(0., StaminaMax));
			if (sprint && SprintDrain > 0.)
			{
				Stamina = max(0., Stamina - SprintDrain * dt);
				if (Stamina <= 0.) Exhausted = true;
				DelayLeft = max(0., RegenDelay);
			}
			else if (DelayLeft > 0.) DelayLeft = max(0., DelayLeft - dt);
			else Stamina = min(max(0., StaminaMax), Stamina + max(0., StaminaRegen) * dt);
			if (Stamina > 0. && Stamina >= clamp(StaminaResume, 0., max(0., StaminaMax))) Exhausted = false;
		}
		pawn.RNShowStamina = ShowStaminaBar && EnableStamina && !IsFallback;
		pawn.RNStamina = Stamina;
		pawn.RNStaminaMax = StaminaMax;
		pawn.RNStaminaBarWidth = StaminaBarWidth;
		pawn.RNStaminaBarHeight = StaminaBarHeight;
		pawn.RNStaminaBarOffset = StaminaBarOffset;
		pawn.RNStaminaRingRadius = StaminaRingRadius;
		pawn.RNStaminaRingThickness = StaminaRingThickness;
		pawn.RNStaminaRingStartAngle = StaminaRingStartAngle;
		pawn.RNStaminaBarFill = StaminaBarFill;
		pawn.RNStaminaBarLow = StaminaBarLow;
		pawn.RNStaminaBarBack = StaminaBarBack;

		if (EnableSlide && ground && crouch && !WasCrouching
			&& pawn.Vel.XY.Length() >= max(0., SlideMinSpeed) && SlideDuration > 0.)
		{
			SlideLeft = SlideDuration;
			double speed = pawn.Vel.XY.Length();
			if (speed > 0.) pawn.Vel += (pawn.Vel.X / speed * SlideImpulse,
				pawn.Vel.Y / speed * SlideImpulse, 0.);
		}
		WasCrouching = crouch;
		if (SlideLeft > 0.)
		{
			if (!ground || (cmd.buttons & BT_JUMP))
			{
				SlideLeft = 0.;
				if (!crouch) p.crouching = 1;
			}
			else
			{
				p.crouching = -1;
				pawn.Vel = (pawn.Vel.X * clamp(SlideDrag, 0., 1.),
					pawn.Vel.Y * clamp(SlideDrag, 0., 1.), pawn.Vel.Z);
				SlideLeft = max(0., SlideLeft - dt);
				if (SlideLeft == 0. && !crouch) p.crouching = 1;
			}
		}
		if (p.jumpTics != 0)
		{
			p.jumpTics--;
			if (p.onground && p.jumpTics < -18) p.jumpTics = 0;
		}
		if (EnableBhop && ground && (cmd.buttons & BT_JUMP)) p.jumpTics = 0;
	}

	override void DriveCrouch(PlayerPawn pawn, bool frozen)
	{
		let p = pawn.player;
		UserCmd cmd = p.cmd;
		if (cmd.buttons & BT_JUMP) cmd.buttons &= ~BT_CROUCH;
		if (pawn.CanCrouch() && p.health > 0 && level.IsCrouchingAllowed())
		{
			if (!frozen)
			{
				int direction = p.crouching;
				if (direction == 0) direction = (cmd.buttons & BT_CROUCH) ? -1 : 1;
				else if (cmd.buttons & BT_CROUCH) p.crouching = 0;
				if (direction == 1 && p.crouchfactor < 1. && pawn.Pos.Z + pawn.Height < pawn.ceilingz)
					pawn.CrouchMove(1);
				else if (direction == -1 && p.crouchfactor > 0.5) pawn.CrouchMove(-1);
			}
		}
		else p.Uncrouch();
		p.crouchoffset = -pawn.ViewHeight * (1. - p.crouchfactor);
	}

	override void DriveMovement(PlayerPawn pawn)
	{
		let p = pawn.player;
		UserCmd cmd = p.cmd;
		if ((cmd.buttons & BT_TURN180) && !(p.oldbuttons & BT_TURN180)) p.turnticks = PlayerPawn.TURN180_TICKS;
		if (p.turnticks)
		{
			p.turnticks--;
			pawn.A_SetAngle(pawn.Angle + 180. / (TICRATE / 4 + 1), SPF_INTERPOLATE);
		}
		else pawn.Angle += cmd.yaw * (360. / 65536.);

		p.onground = pawn.Pos.Z <= pawn.floorz || pawn.bOnMobj || pawn.bMBFBouncer
			|| (p.cheats & CF_NOCLIP2);
		if (p.onground && GroundFriction > 0. && !pawn.waterlevel && !pawn.bNoGravity)
		{
			double drag = max(0., 1. - GroundFriction / TICRATE);
			pawn.Vel = (pawn.Vel.X * drag, pawn.Vel.Y * drag, pawn.Vel.Z);
		}

		double f = cmd.forwardmove, s = cmd.sidemove;
		double magnitude = sqrt(f*f + s*s);
		if (magnitude > 0. && MoveInputScale > 0.)
		{
			double x = (cos(pawn.Angle)*f + sin(pawn.Angle)*s) / magnitude;
			double y = (sin(pawn.Angle)*f - cos(pawn.Angle)*s) / magnitude;
			bool sprint = EnableSprint && (cmd.buttons & SprintButton) != 0
				&& f > 0. && !(cmd.buttons & BT_CROUCH)
				&& (!EnableStamina || (Stamina > 0. && !Exhausted));
			double scale = max(0., WalkScale);
			if (sprint) scale *= max(0., SprintScale);
			if (p.crouchfactor < 1.) scale *= max(0., CrouchScale);
			double wish = max(0., GroundSpeed) * scale
				* min(1., magnitude / MoveInputScale) * p.crouchfactor;
			bool airborne = !p.onground && !pawn.bNoGravity && !pawn.waterlevel;
			if (airborne) wish = min(wish, max(0., AirWishSpeed));
			double accel = airborne ? AirAcceleration : GroundAcceleration;
			double add = min(wish - (pawn.Vel.X*x + pawn.Vel.Y*y),
				max(0., accel) * wish / TICRATE);
			if (add > 0.) pawn.Vel += (x*add, y*add, 0.);
			if (!(p.cheats & CF_PREDICTING)) pawn.PlayRunning();
		}
		if (cmd.buttons & BT_JUMP)
		{
			if (p.crouchoffset != 0.) p.crouching = 1;
			else if (pawn.waterlevel >= 2) pawn.Vel.Z = SwimJumpSpeed;
			else if (pawn.bNoGravity) pawn.Vel.Z = FlyJumpSpeed;
			else if (level.IsJumpingAllowed() && p.onground && p.jumpTics == 0)
			{
				double lift = max(0., JumpSpeed) * 35. / TICRATE;
				pawn.Vel.Z += lift;
				pawn.bOnMobj = false;
				p.jumpTics = -1;
				if (!(p.cheats & CF_PREDICTING)) pawn.A_StartSound("*jump", CHAN_BODY);
			}
		}
		if (cmd.upmove == -32768)
		{
			if (pawn.bNoGravity && pawn.waterlevel < 2) pawn.bNoGravity = false;
		}
		else if (cmd.upmove != 0 && (pawn.waterlevel >= 2 || pawn.bFly || (p.cheats & CF_NOCLIP2)))
		{
			pawn.Vel.Z = clamp(cmd.upmove, -0x300, 0x300) / 128. * VerticalSpeedScale;
			if (pawn.waterlevel < 2 && !pawn.bNoGravity)
			{
				pawn.bFly = true;
				pawn.bNoGravity = true;
			}
		}
	}

	override void Camera(PlayerPawn pawn)
	{
		if (!IsFallback && pawn.RNGetMovementDriver() != self)
		{
			ResetCamera(pawn);
			return;
		}
		if (!CameraEnabled)
		{
			ResetCamera(pawn);
			return;
		}
		CameraActive = true;
		double dt = 1. / TICRATE;
		double alpha = clamp(CameraResponse * dt, 0., 1.);
		double crouchTarget = pawn.player.crouchviewdelta;
		CameraCrouch += (crouchTarget - CameraCrouch) * clamp(CameraCrouchResponse * dt, 0., 1.);
		double speed = pawn.Vel.XY.Length();
		double moving = clamp(speed / max(1., SlideMinSpeed), 0., 1.);
		CameraPhase += max(0., CameraFrequency) * 360. * dt * moving;
		if (CameraPhase >= 360.) CameraPhase -= 360. * int(CameraPhase / 360.);
		UserCmd cmd = pawn.player.cmd;
		double strafe = cmd.sidemove > 0 ? 1. : (cmd.sidemove < 0 ? -1. : 0.);
		bool run = EnableSprint && (cmd.buttons & SprintButton) && !Exhausted
			&& cmd.forwardmove > 0 && !(cmd.buttons & BT_CROUCH);
		CameraSlide += ((SlideLeft > 0. ? 1. : 0.) - CameraSlide) * alpha;
		double rollTarget = -strafe * CameraStrafeRoll * moving + CameraSlide * CameraSlideRoll;
		double oldRoll = CameraRoll, oldPitch = CameraPitch;
		CameraRoll += (rollTarget - CameraRoll) * alpha;

		let parkour = RNContextParkour(pawn.RNGetPlugin("RNContextParkour"));
		if (parkour && parkour.VaultSerial != LastVaultSerial)
		{
			LastVaultSerial = parkour.VaultSerial;
			CameraVaultTime = max(0., CameraVaultDuration);
		}
		double vault = 0.;
		if (CameraVaultTime > 0. && CameraVaultDuration > 0.)
		{
			vault = sin(180. * clamp(CameraVaultTime / CameraVaultDuration, 0., 1.));
			CameraVaultTime = max(0., CameraVaultTime - dt);
		}
		double pitchTarget = -CameraVaultPitch * vault;
		CameraPitch += (pitchTarget - CameraPitch) * alpha;
		double amplitude = pawn.player.onground ? moving * (run ? CameraRunBob : CameraWalkBob) : 0.;
		CameraAmplitude += (amplitude - CameraAmplitude) * alpha;
		double bob = sin(CameraPhase * 2.) * CameraAmplitude;
		pawn.player.viewz = clamp(pawn.player.viewz + CameraCrouch - crouchTarget
			+ bob + CameraVaultLift * vault - CameraSlide * CameraSlideDrop, pawn.floorz + 4., pawn.ceilingz - 4.);
		if (CameraRoll != 0. || oldRoll != 0.) pawn.A_SetViewRoll(CameraRoll, SPF_INTERPOLATE);
		if (CameraPitch != 0. || oldPitch != 0.) pawn.A_SetViewPitch(CameraPitch, SPF_INTERPOLATE);
	}

	override void ResetCamera(PlayerPawn pawn)
	{
		if (!CameraActive) return;
		pawn.A_SetViewRoll(0., SPF_INTERPOLATE);
		pawn.A_SetViewPitch(0., SPF_INTERPOLATE);
		CameraActive = false;
		CameraCrouch = CameraRoll = CameraPitch = CameraVaultTime = 0.;
		CameraAmplitude = CameraSlide = 0.;
	}
}

class RNContextParkour : RNPlug
{
	override int MovementPriority() { return MovementEnabled ? 1 : 0; }
	RNSourceMovement FallbackMovement;
	double FallbackGroundSpeed, FallbackAcceleration, FallbackFriction;
	bool MovementEnabled, EnableVault;
	double Reach, ProbeHeight, ClearanceHeight, LandingDistance, VaultLift, VaultSpeed, Cooldown;
	double CooldownLeft;
	bool JumpHeld, Pending;
	int VaultSerial;
	bool VaultCameraEnabled, VaultCameraActive;
	double VaultCameraDuration, VaultCameraLift, VaultCameraPitch, VaultCameraResponse;
	double VaultCameraLeft, VaultCameraCurrentPitch;

	override void InitDefaults()
	{
		MovementEnabled = true; EnableVault = true;
		Reach = 28.; ProbeHeight = 20.; ClearanceHeight = 52.;
		LandingDistance = 40.; VaultLift = 7.; VaultSpeed = 7.; Cooldown = 0.5;
		VaultCameraEnabled = true;
		VaultCameraDuration = 0.35; VaultCameraLift = 1.5; VaultCameraPitch = 3.; VaultCameraResponse = 10.;
		FallbackGroundSpeed = 8.; FallbackAcceleration = 10.; FallbackFriction = 4.;
	}

	override void Start()
	{
		FallbackMovement = RNSourceMovement(new("RNSourceMovement"));
		FallbackMovement.InitDefaults();
		FallbackMovement.IsFallback = true;
		FallbackMovement.EnableSprint = false;
		FallbackMovement.EnableStamina = false;
		FallbackMovement.EnableSlide = false;
		FallbackMovement.EnableBhop = false;
		FallbackMovement.CameraEnabled = false;
		FallbackMovement.GroundSpeed = FallbackGroundSpeed;
		FallbackMovement.GroundAcceleration = FallbackAcceleration;
		FallbackMovement.GroundFriction = FallbackFriction;
		FallbackMovement.Start();
	}

	override void DriveCrouch(PlayerPawn pawn, bool frozen)
	{
		FallbackMovement.DriveCrouch(pawn, frozen);
	}

	override void DriveMovement(PlayerPawn pawn)
	{
		FallbackMovement.DriveMovement(pawn);
	}

	override void Prepare(PlayerPawn pawn)
	{
		if (!MovementEnabled)
		{
			Pending = false;
			return;
		}
		if (pawn.RNGetMovementDriver() == self) FallbackMovement.Prepare(pawn);
		UserCmd cmd = pawn.player.cmd;
		bool jump = (cmd.buttons & BT_JUMP) != 0;
		Pending = false;
		CooldownLeft = max(0., CooldownLeft - 1. / TICRATE);
		if (EnableVault && jump && !JumpHeld && CooldownLeft <= 0.
			&& cmd.forwardmove > 0 && !pawn.waterlevel && !pawn.bNoGravity
			&& (pawn.Pos.Z <= pawn.floorz || pawn.bOnMobj)
			&& Reach > 0. && ProbeHeight > 0. && ClearanceHeight > ProbeHeight
			&& LandingDistance > 0.)
		{
			FLineTraceData low, high, landing;
			bool blocked = pawn.LineTrace(pawn.Angle, Reach, 0., TRF_BLOCKSELF | TRF_THRUACTORS,
				ProbeHeight, 0., 0., low) && low.HitLine != null;
			bool above = pawn.LineTrace(pawn.Angle, Reach, 0., TRF_BLOCKSELF | TRF_THRUACTORS,
				ClearanceHeight, 0., 0., high);
			bool hasLanding = pawn.LineTrace(pawn.Angle, ClearanceHeight + pawn.FullHeight, 90.,
				TRF_BLOCKSELF | TRF_THRUACTORS, ClearanceHeight, LandingDistance, 0., landing);
			Pending = blocked && !above && hasLanding && landing.HitType == TRACE_HitFloor
				&& landing.HitLocation.Z <= pawn.Pos.Z + ClearanceHeight;
		}
		JumpHeld = jump;
	}

	override void AfterMove(PlayerPawn pawn)
	{
		if (!MovementEnabled) return;
		if (!Pending) return;
		Pending = false;
		double x = cos(pawn.Angle), y = sin(pawn.Angle);
		double along = pawn.Vel.X*x + pawn.Vel.Y*y;
		double boost = max(0., VaultSpeed - along);
		pawn.Vel += (x*boost, y*boost, max(0., VaultLift - pawn.Vel.Z));
		CooldownLeft = max(0., Cooldown);
		VaultSerial++;
		VaultCameraLeft = max(0., VaultCameraDuration);
	}

	override void Camera(PlayerPawn pawn)
	{
		if (!MovementEnabled || !VaultCameraEnabled || pawn.RNGetMovementDriver() != self)
		{
			ResetCamera(pawn);
			return;
		}
		double pulse = 0.;
		if (VaultCameraLeft > 0. && VaultCameraDuration > 0.)
		{
			pulse = sin(180. * clamp(VaultCameraLeft / VaultCameraDuration, 0., 1.));
			VaultCameraLeft = max(0., VaultCameraLeft - 1. / TICRATE);
		}
		if (pulse > 0.) VaultCameraActive = true;
		if (!VaultCameraActive) return;
		VaultCameraCurrentPitch += (-VaultCameraPitch * pulse - VaultCameraCurrentPitch)
			* clamp(VaultCameraResponse / TICRATE, 0., 1.);
		pawn.player.viewz = clamp(pawn.player.viewz + VaultCameraLift * pulse, pawn.floorz + 4., pawn.ceilingz - 4.);
		pawn.A_SetViewPitch(VaultCameraCurrentPitch, SPF_INTERPOLATE);
		if (pulse == 0. && abs(VaultCameraCurrentPitch) < 0.001) ResetCamera(pawn);
	}

	override void ResetCamera(PlayerPawn pawn)
	{
		if (VaultCameraActive) pawn.A_SetViewPitch(0., SPF_INTERPOLATE);
		VaultCameraActive = false;
		VaultCameraLeft = VaultCameraCurrentPitch = 0.;
	}
}
