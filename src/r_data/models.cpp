/*
** models.cpp
**
** General model handling code
**
**---------------------------------------------------------------------------
**
** Copyright 2005-2016 Christoph Oelckers
** Copyright 2017-2025 GZDoom Maintainers and Contributors
** Copyright 2025-2026 UZDoom Maintainers and Contributors
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
**---------------------------------------------------------------------------
**
*/

#include "filesystem.h"
#include "cmdlib.h"
#include "sc_man.h"
#include "m_crc32.h"
#include "c_console.h"
#include "g_game.h"
#include "doomstat.h"
#include "g_level.h"
#include "r_state.h"
#include "d_player.h"
#include "g_levellocals.h"
#include "r_utility.h"
#include "models.h"
#include "model_kvx.h"
#include "i_time.h"
#include "texturemanager.h"
#include "modelrenderer.h"
#include "actor.h"
#include "actorinlines.h"
#include "v_video.h"
#include "hw_bonebuffer.h"
#include "hw_cvars.h"
#include <algorithm>
#include <vector>
#include "a_dynlight.h"
#include "p_trace.h"


#ifdef _MSC_VER
#pragma warning(disable:4244) // warning C4244: conversion from 'double' to 'float', possible loss of data
#endif

CVAR(Bool, gl_interpolate_model_frames, true, CVAR_ARCHIVE)
CVAR(Bool, models_shadows, true, CVAR_ARCHIVE | CVAR_GLOBALCONFIG)
CVAR(Float, models_shadows_yaw, 0.f, CVAR_ARCHIVE | CVAR_GLOBALCONFIG)
CVAR(Float, models_shadows_pitch, 60.f, CVAR_ARCHIVE | CVAR_GLOBALCONFIG)
CUSTOM_CVAR(Float, models_shadows_distance, 256.f, CVAR_ARCHIVE | CVAR_GLOBALCONFIG)
{
	if (self < 0.f) self = 0.f;
}
float ModelShadowPassAlpha = MODEL_SHADOW_ALPHA;

EXTERN_CVAR (Bool, r_drawvoxels)

extern TDeletingArray<FVoxel *> Voxels;
extern TDeletingArray<FVoxelDef *> VoxelDefs;

void RenderFrameModels(FModelRenderer* renderer, FLevelLocals* Level, const FSpriteModelFrame *smf, const FState* curState, int curTics, double tic, FTranslationID translation, AActor* actor);

// Plane in GL coordinates, with a small vertical offset to avoid depth fighting.
struct ModelShadowPlane
{
	double p[4];
};

static ModelShadowPlane ModelReceiverPlane(const AActor *actor)
{
	const auto *sector = actor->floorsector;
	if (sector && fabs(sector->floorplane.ZatPoint(actor->Pos()) - actor->floorz) < 0.1)
	{
		const auto &n = sector->floorplane.Normal();
		return {{ n.X, n.Z, n.Y, sector->floorplane.fD() - n.Z * MODEL_SHADOW_LIFT }};
	}
	// Three-dimensional floors and other support surfaces may differ from the sector floor.
	return {{ 0.0, 1.0, 0.0, -actor->floorz - MODEL_SHADOW_LIFT }};
}

// Project onto P along a direction (w=0) or from a point light (w=1).
// A tiny identity component keeps the transform invertible for normal handling.
static VSMatrix ShadowProjectionMatrix(const ModelShadowPlane &plane, const DVector3 &source, bool point)
{
	const double l[4] = { source.X, source.Y, source.Z, point ? 1.0 : 0.0 };
	double dot = 0.0;
	for (int i = 0; i < 4; ++i)
		dot += plane.p[i] * l[i];
	alignas(16) float m[16];
	for (int col = 0; col < 4; ++col)
		for (int row = 0; row < 4; ++row)
			m[col * 4 + row] = float(((row == col ? dot : 0.0) -
				(1.0 - MODEL_SHADOW_FLATTEN) * l[row] * plane.p[col]) / dot);
	VSMatrix result;
	result.loadMatrix(m);
	return result;
}

// Bound projected model draws independently of shadow map texture resolution.
static int ModelShadowSampleCount()
{
	if (gl_shadowmap_filter <= 0)
		return 1;
	return 2 + 2 * std::min(int(gl_shadowmap_filter), 3);
}

// Direction of a shadow pass: the centre direction tilted by a Vogel disk offset whose spread follows gl_shadowmap_filter.
// The projection divides by dir.Y only through ratios, so the vector does not need to be normalised.
static DVector3 ModelShadowSampleDir(const DVector3 &centre, int i, int samples)
{
	double spreadDeg = 0.0;
	switch (gl_shadowmap_filter)
	{
	case 1: spreadDeg = 2.0; break;
	case 2: spreadDeg = 4.0; break;
	case 3: spreadDeg = 6.0; break;
	default: spreadDeg = 0.0; break;
	}
	if (samples <= 1 || spreadDeg <= 0.0)
		return centre;

	const double len = sqrt(centre.X * centre.X + centre.Y * centre.Y + centre.Z * centre.Z);
	const DVector3 n(centre.X / len, centre.Y / len, centre.Z / len);
	// Orthonormal basis (u, v) around n.
	const DVector3 a = fabs(n.Y) < 0.9 ? DVector3(0.0, 1.0, 0.0) : DVector3(1.0, 0.0, 0.0);
	DVector3 u(a.Y * n.Z - a.Z * n.Y, a.Z * n.X - a.X * n.Z, a.X * n.Y - a.Y * n.X);
	const double ul = sqrt(u.X * u.X + u.Y * u.Y + u.Z * u.Z);
	u = DVector3(u.X / ul, u.Y / ul, u.Z / ul);
	const DVector3 v(n.Y * u.Z - n.Z * u.Y, n.Z * u.X - n.X * u.Z, n.X * u.Y - n.Y * u.X);

	const double r = sqrt((i + 0.5) / samples) * tan(spreadDeg * M_PI / 180.0);
	const double theta = i * 2.39996322972865332;
	const double c = cos(theta) * r;
	const double s = sin(theta) * r;
	const DVector3 d(n.X + u.X * c + v.X * s, n.Y + u.Y * c + v.Y * s, n.Z + u.Z * c + v.Z * s);
	// Never let a tilted pass point upwards (it would not reach the floor).
	return d.Y < -1e-4 ? d : n;
}

static double ModelShadowSpreadDeg()
{
	switch (gl_shadowmap_filter)
	{
	case 1: return 2.0;
	case 2: return 4.0;
	case 3: return 6.0;
	default: return 0.0;
	}
}

// Orthonormal basis (u, v) around the unit vector n.
static void ModelShadowBasis(const DVector3 &n, DVector3 &u, DVector3 &v)
{
	const DVector3 a = fabs(n.Y) < 0.9 ? DVector3(0.0, 1.0, 0.0) : DVector3(1.0, 0.0, 0.0);
	u = DVector3(a.Y * n.Z - a.Z * n.Y, a.Z * n.X - a.X * n.Z, a.X * n.Y - a.Y * n.X);
	const double ul = sqrt(u.X * u.X + u.Y * u.Y + u.Z * u.Z);
	u = DVector3(u.X / ul, u.Y / ul, u.Z / ul);
	v = DVector3(n.Y * u.Z - n.Z * u.Y, n.Z * u.X - n.X * u.Z, n.X * u.Y - n.Y * u.X);
}

// Shadow source of a model.
struct ModelShadowInfo
{
	bool point = false;	// true: projection from the light position; false: parallel projection along dir
	DVector3 pos;		// point light position (GL world space)
	DVector3 dir;		// parallel direction (GL world space, pointing downwards)
	double dist = 0.0;	// distance from that light to the actor
};

// Light position of pass i for a point light: the light jittered in a disk perpendicular to the light->actor axis.
// The spread is an angle (gl_shadowmap_filter), so the penumbra widens with the distance from the light.
static DVector3 ModelShadowSampleLight(const ModelShadowInfo &s, int i, int samples, const DVector3 &actorGL)
{
	const double spreadDeg = ModelShadowSpreadDeg();
	if (samples <= 1 || spreadDeg <= 0.0)
		return s.pos;
	DVector3 axis(actorGL.X - s.pos.X, actorGL.Y - s.pos.Y, actorGL.Z - s.pos.Z);
	const double len = sqrt(axis.X * axis.X + axis.Y * axis.Y + axis.Z * axis.Z);
	if (len < 1e-6)
		return s.pos;
	const DVector3 n(axis.X / len, axis.Y / len, axis.Z / len);
	DVector3 u, v;
	ModelShadowBasis(n, u, v);
	const double r = sqrt((i + 0.5) / samples) * tan(spreadDeg * M_PI / 180.0) * s.dist;
	const double theta = i * 2.39996322972865332;
	const double c = cos(theta) * r;
	const double sn = sin(theta) * r;
	return DVector3(s.pos.X + u.X * c + v.X * sn, s.pos.Y + u.Y * c + v.Y * sn, s.pos.Z + u.Z * c + v.Z * sn);
}

// Use the nearest active light above the actor, or the configured direction.
static ModelShadowInfo ComputeModelShadow(FLevelLocals *Level, AActor *actor)
{
	ModelShadowInfo info;
	const DVector3 apos = actor->Pos();
	FDynamicLight *best = nullptr;
	double bestDist2 = 1e300;
	if (Level != nullptr)
	{
		for (FDynamicLight *l = Level->lights; l != nullptr; l = l->next)
		{
			if (!l->IsActive() || !l->ShouldLightActor(actor))
				continue;
			if (l->IsSubtractive())
				continue;
			const DVector3 d = apos - l->Pos;	// light -> actor, in Doom coordinates (Z is up)
			const double dist2 = d.LengthSquared();
			const double r = l->GetRadius();
			if (r <= 0.0)
				continue;
			// A light almost coplanar with the top of a caster produces an
			// unbounded point projection. Use the directional fallback instead.
			const double clearance = std::max(8.0, double(actor->Height) * 0.25);
			if (dist2 >= r * r || l->Z() <= apos.Z + actor->Height + clearance)
				continue;
			if (dist2 < bestDist2)
			{
				bestDist2 = dist2;
				best = l;
			}
		}
	}
	if (best != nullptr)
	{
		info.point = true;
		info.pos = DVector3(best->Pos.X, best->Pos.Z, best->Pos.Y);	// Doom (x, y, z) -> GL world (x, z, y)
		info.dist = sqrt(bestDist2);
	}
	else
	{
		const double yaw = models_shadows_yaw * M_PI / 180.0;
		const double pitch = std::max(5.0, std::min(85.0, double(models_shadows_pitch))) * M_PI / 180.0;
		info.dir = DVector3(cos(pitch) * cos(yaw), -sin(pitch), cos(pitch) * sin(yaw));
	}
	return info;
}

// Test in map coordinates. The trace follows sector openings and solid
// 3D floors, independently of the camera's visible geometry.
static bool ModelShadowPathBlocked(AActor *actor, const DVector3 &start, const DVector3 &end, FTraceResults *results = nullptr)
{
	const DVector3 delta = end - start;
	const double length = delta.Length();
	if (length < 0.01 || !actor->Sector) return false;
	auto *subsector = actor->Level->PointInRenderSubsector(start);
	if (!subsector || !subsector->sector) return true;
	FTraceResults local{};
	const bool blocked = Trace(start, subsector->sector, delta * (1.0 / length), length, 0, ML_BLOCKEVERYTHING,
		actor, local, TRACE_PortalRestrict);
	if (results) *results = local;
	return blocked;
}

enum class ModelShadowReceiverType { Blocked, Floor, Wall };

// Turn the first blocking linedef into a vertical receiver plane. The projected
// mesh can then land on that wall instead of dropping the whole shadow pass.
static ModelShadowPlane ModelShadowWallPlane(const line_t *line, const DVector3 &hit, const DVector3 &source)
{
	const double dx = line->v2->fX() - line->v1->fX();
	const double dy = line->v2->fY() - line->v1->fY();
	const double length = hypot(dx, dy);
	if (length < 1e-6) return {{ 0.0, 1.0, 0.0, -hit.Y - MODEL_SHADOW_LIFT }};
	double nx = dy / length;
	double ny = -dx / length;
	// Keep the lift on the side containing the light/source.
	if (nx * (source.X - hit.X) + ny * (source.Z - hit.Z) < 0.0)
	{
		nx = -nx;
		ny = -ny;
	}
	const double x = line->v1->fX();
	const double y = line->v1->fY();
	return {{ nx, 0.0, ny, -nx * x - ny * y - MODEL_SHADOW_LIFT }};
}

// Find where the caster's centre projection first meets a receiver. A linedef
// hit becomes a wall plane; other blocking geometry still rejects the pass.
static ModelShadowReceiverType ModelShadowReceiver(AActor *actor, const ModelShadowPlane &floorPlane,
	const DVector3 &source, bool point, ModelShadowPlane &receiver)
{
	receiver = floorPlane;
	const DVector3 top(actor->X(), actor->Z() + actor->Height, actor->Y());
	const DVector3 dir = point ? top - source : source;
	const double denom = floorPlane.p[0] * dir.X + floorPlane.p[1] * dir.Y + floorPlane.p[2] * dir.Z;
	if (fabs(denom) < 1e-6) return ModelShadowReceiverType::Blocked;
	const double height = floorPlane.p[0] * top.X + floorPlane.p[1] * top.Y + floorPlane.p[2] * top.Z + floorPlane.p[3];
	const double t = std::max(0.0, -height / denom);
	const DVector3 start(actor->X(), actor->Y(), actor->floorz + 2.0);
	const DVector3 end(top.X + dir.X * t, top.Z + dir.Z * t, top.Y + dir.Y * t + 2.0);
	FTraceResults hit{};
	if (!ModelShadowPathBlocked(actor, start, end, &hit))
		return ModelShadowReceiverType::Floor;
	if (hit.HitType != TRACE_HitWall || hit.Line == nullptr)
		return ModelShadowReceiverType::Blocked;
	receiver = ModelShadowWallPlane(hit.Line, DVector3(hit.HitPos.X, hit.HitPos.Z, hit.HitPos.Y),
		point ? source : DVector3(-source.X, -source.Y, -source.Z));
	return ModelShadowReceiverType::Wall;
}

// Normalised weight of pass i (Gaussian in the Vogel disk radius, heavier at the centre of the light direction).
// The weights sum to 1, so with per-pass alpha = 1 - (1 - A)^w the stacked passes give exactly A.
static double ModelShadowSampleWeight(int i, int samples)
{
	if (samples <= 1)
		return 1.0;
	static const auto weights = [] {
		struct Table { double value[9][8] = {}; } table;
		for (int n = 2; n <= 8; ++n)
		{
			double sum = 0.0;
			for (int k = 0; k < n; ++k)
				sum += table.value[n][k] = exp(-2.0 * (k + 0.5) / n);
			for (int k = 0; k < n; ++k)
				table.value[n][k] /= sum;
		}
		return table;
	}();
	return weights.value[samples][i];
}

// Resolve the same skin overrides used by the model draw, including surface skins.
static bool ModelHasDefinedBrightmap(const FSpriteModelFrame *smf, DActorModelData *data)
{
	const unsigned count = data ? std::max(unsigned(smf->modelsAmount), data->models.Size()) : smf->modelsAmount;
	for (unsigned i = 0; i < count; ++i)
	{
		FTextureID skin;
		skin.SetNull();
		if (i < smf->skinIDs.Size()) skin = smf->skinIDs[i];
		if (data && i < data->skinIDs.Size() && data->skinIDs[i].isValid())
			skin = data->skinIDs[i];
		if (R_TextureHasDefinedBrightmap(skin)) return true;

		for (unsigned surface = 0; surface < MD3_MAX_SURFACES; ++surface)
		{
			FTextureID surfaceSkin;
			surfaceSkin.SetNull();
			const unsigned index = i * MD3_MAX_SURFACES + surface;
			if (index < smf->surfaceskinIDs.Size()) surfaceSkin = smf->surfaceskinIDs[index];
			if (data && i < data->models.Size() && surface < data->models[i].surfaceSkinIDs.Size() &&
				data->models[i].surfaceSkinIDs[surface].isValid())
				surfaceSkin = data->models[i].surfaceSkinIDs[surface];
			if (R_TextureHasDefinedBrightmap(surfaceSkin)) return true;
		}
	}
	return false;
}

// Only project models close to their support floor. Hanging and floating
// decorations can have a floorz far below their visible geometry.
static bool ModelCanProjectToFloor(const AActor *actor, const FSpriteModelFrame *smf)
{
	if (actor->flags & MF_SPAWNCEILING)
		return false;

	const double bottom = actor->Z() + smf->zoffset;
	const double floor = actor->floorz;
	const double top = bottom + std::max(0.0, double(actor->Height));
	if (bottom < floor - 16.0 || bottom > floor + 16.0)
		return false;
	return actor->ceilingz - top > 8.0;
}

double ModelShadowDrawDistance()
{
	return models_shadows ? double(models_shadows_distance) : 0.0;
}

// Fade by distance to the projected segment, including its far end. This
// keeps a shadow visible when its caster is outside the camera frustum.
static float ModelShadowDistanceFade(const AActor *actor, const ModelShadowInfo &shadow,
	const ModelShadowPlane &plane, const DVector3 &viewpos)
{
	const double limit = ModelShadowDrawDistance();
	if (limit <= 0.0) return 0.f;
	DVector3 top(actor->X(), actor->Z() + actor->Height, actor->Y());
	const double height = plane.p[0] * top.X + plane.p[1] * top.Y + plane.p[2] * top.Z + plane.p[3];
	DVector3 dir = shadow.point ? DVector3(top.X - shadow.pos.X, top.Y - shadow.pos.Y, top.Z - shadow.pos.Z) : shadow.dir;
	const double denom = plane.p[0] * dir.X + plane.p[1] * dir.Y + plane.p[2] * dir.Z;
	double t = fabs(denom) > 1e-6 ? std::max(0.0, -height / denom) : 0.0;
	const double endX = top.X + dir.X * t, endY = top.Z + dir.Z * t;
	const double dx = endX - actor->X(), dy = endY - actor->Y();
	const double len2 = dx * dx + dy * dy;
	const double along = len2 > 1e-6 ? std::max(0.0, std::min(1.0,
		((viewpos.X - actor->X()) * dx + (viewpos.Y - actor->Y()) * dy) / len2)) : 0.0;
	const double dist = std::max(0.0, hypot(viewpos.X - actor->X() - along * dx,
		viewpos.Y - actor->Y() - along * dy) - actor->RenderRadius());
	const double f = std::max(0.0, std::min(1.0, (limit - dist) / (limit * 0.25)));
	return float(f * f * (3.0 - 2.0 * f));
}

void RenderModelShadow(FModelRenderer *renderer, float x, float y, float z, FSpriteModelFrame *smf,
	AActor *actor, double ticFrac, const DVector3 &viewpos)
{
	const int smf_flags = smf->getFlags(actor->modelData);
	if (ModelShadowDrawDistance() <= 0.0 || (smf_flags & MDL_DONTCASTSHADOW) ||
		!ModelCanProjectToFloor(actor, smf) || R_ActorHasShadowExclusion(actor) ||
		ModelHasDefinedBrightmap(smf, actor->modelData.ForceGet()))
		return;

	const ModelShadowInfo shadow = ComputeModelShadow(actor->Level, actor);
	const ModelShadowPlane plane = ModelReceiverPlane(actor);
	const float fade = ModelShadowDistanceFade(actor, shadow, plane, viewpos);
	if (fade <= 0.f) return;
	const DVector2 scale = actor->InterpolatedScale(ticFrac);
	const float orientation = scale.X * smf->xscale * scale.X * smf->yscale * scale.Y * smf->zscale;
	const VSMatrix objectToWorldMatrix = smf->ObjectToWorldMatrix(actor, x, y, z, ticFrac);
	const DVector3 actorGL(actor->X(), actor->Z(), actor->Y());
	FTranslationID translation = (smf_flags & MDL_IGNORETRANSLATION) ? NO_TRANSLATION : actor->Translation;
	const int shadowFlags = smf_flags | MDL_SHADOWPASS | MDL_DONTCULLBACKFACES;
	const int samples = ModelShadowSampleCount();
	for (int i = 0; i < samples; i++)
	{
		ModelShadowPassAlpha = 1.f - powf(1.f - MODEL_SHADOW_ALPHA * fade, float(ModelShadowSampleWeight(i, samples)));
		VSMatrix shadowMatrix;
		if (shadow.point)
		{
			const DVector3 lightGL = ModelShadowSampleLight(shadow, i, samples, actorGL);
			if (plane.p[0] * lightGL.X + plane.p[1] * lightGL.Y + plane.p[2] * lightGL.Z + plane.p[3] <= 0.01)
				continue;
			// A light on the other side of a solid wall cannot cast this shadow.
			const DVector3 centre(actor->X(), actor->Y(), actor->Z() + actor->Height * 0.5);
			if (ModelShadowPathBlocked(actor, centre, DVector3(lightGL.X, lightGL.Z, lightGL.Y)))
				continue;
			ModelShadowPlane receiver;
			const auto receiverType = ModelShadowReceiver(actor, plane, lightGL, true, receiver);
			if (receiverType == ModelShadowReceiverType::Blocked)
				continue;
			shadowMatrix = ShadowProjectionMatrix(receiver, lightGL, true);
		}
		else
		{
			const DVector3 dir = ModelShadowSampleDir(shadow.dir, i, samples);
			if (plane.p[0] * dir.X + plane.p[1] * dir.Y + plane.p[2] * dir.Z >= -0.0001)
				continue;
			ModelShadowPlane receiver;
			const auto receiverType = ModelShadowReceiver(actor, plane, dir, false, receiver);
			if (receiverType == ModelShadowReceiverType::Blocked)
				continue;
			shadowMatrix = ShadowProjectionMatrix(receiver, dir, false);
		}
		shadowMatrix.multMatrix(objectToWorldMatrix);
		renderer->BeginDrawModel(actor->RenderStyle, shadowFlags, shadowMatrix, orientation < 0);
		RenderFrameModels(renderer, actor->Level, smf, actor->state, actor->tics, ticFrac, translation, actor);
		renderer->EndDrawModel(actor->RenderStyle, shadowFlags);
	}
}

void RenderModel(FModelRenderer *renderer, float x, float y, float z, FSpriteModelFrame *smf, AActor *actor, double ticFrac)
{
	int smf_flags = smf->getFlags(actor->modelData);
	FTranslationID translation = NO_TRANSLATION;
	if (!(smf_flags & MDL_IGNORETRANSLATION))
		translation = actor->Translation;

	VSMatrix objectToWorldMatrix = smf->ObjectToWorldMatrix(actor, x, y, z, ticFrac);
	const DVector2 scale = actor->InterpolatedScale(ticFrac);
	float scaleFactorX = scale.X * smf->xscale;
	float scaleFactorY = scale.X * smf->yscale;
	float scaleFactorZ = scale.Y * smf->zscale;
	float orientation = scaleFactorX * scaleFactorY * scaleFactorZ;

	renderer->BeginDrawModel(actor->RenderStyle, smf_flags, objectToWorldMatrix, orientation < 0);
	RenderFrameModels(renderer, actor->Level, smf, actor->state, actor->tics, ticFrac, translation, actor);
	renderer->EndDrawModel(actor->RenderStyle, smf_flags);
}

VSMatrix FSpriteModelFrame::ObjectToWorldMatrix(AActor * actor, float x, float y, float z, double ticFrac)
{
	int smf_flags = getFlags(actor->modelData);

	// Setup transformation.
	DRotator angles;

	if (actor->renderflags & RF_INTERPOLATEANGLES) // [Nash] use interpolated angles
		angles = actor->InterpolatedAngles(ticFrac);
	else
		angles = actor->Angles;

	float angle = angles.Yaw.Degrees();
	float pitch = 0;
	float roll = 0;

	// [BB] Workaround for the missing pitch information.
	if ((smf_flags & MDL_PITCHFROMMOMENTUM))
	{
		const double x = actor->Vel.X;
		const double y = actor->Vel.Y;
		const double z = actor->Vel.Z;

		if (actor->Vel.LengthSquared() > EQUAL_EPSILON)
		{
			// [BB] Calculate the pitch using spherical coordinates.
			if (z || x || y) pitch = float(atan(z / sqrt(x*x + y*y)) / M_PI * 180);

			// Correcting pitch if model is moving backwards
			if (fabs(x) > EQUAL_EPSILON || fabs(y) > EQUAL_EPSILON)
			{
				if ((x * cos(angle * M_PI / 180) + y * sin(angle * M_PI / 180)) / sqrt(x * x + y * y) < 0) pitch *= -1;
			}
			else pitch = fabs(pitch);
		}
	}

	// Added MDL_USEACTORPITCH and MDL_USEACTORROLL flags processing.
	// If both flags MDL_USEACTORPITCH and MDL_PITCHFROMMOMENTUM are set, the pitch sums up the actor pitch and the velocity vector pitch.
	if (smf_flags & MDL_USEACTORPITCH)
	{
		double d = angles.Pitch.Degrees();
		if (smf_flags & MDL_BADROTATION) pitch += d;
		else pitch -= d;
	}
	if (smf_flags & MDL_USEACTORROLL) roll += angles.Roll.Degrees();

	// [Nash] take SpriteRotation into account
	angle += actor->SpriteRotation.Degrees();

	double tic = actor->GetModelTimer();

	if (!WorldPaused(true) && !actor->isFrozen())
	{
		tic += ticFrac;
	}

	return ObjectToWorldMatrix(actor->Level, DVector3(x, y, z), DRotator(DAngle::fromDeg(pitch), DAngle::fromDeg(angle), DAngle::fromDeg(roll)), actor->InterpolatedScale(ticFrac), smf_flags, tic);
}

VSMatrix FSpriteModelFrame::ObjectToWorldMatrix(FLevelLocals *Level, DVector3 translation, DRotator rotation, DVector2 scaling, unsigned int flags, double tic)
{
	double rotateOffset = 0;

	if (flags & MDL_ROTATING)
	{
		if (rotationSpeed > 0.0000000001 || rotationSpeed < -0.0000000001)
		{
			double turns = (tic) / (200.0 / rotationSpeed);
			turns -= floor(turns);
			rotateOffset = turns * 360.0;
		}
		else
		{
			rotateOffset = 0.0;
		}
	}

	// y scale for a sprite means height, i.e. z in the world!
	float scaleFactorX = scaling.X * xscale;
	float scaleFactorY = scaling.X * yscale;
	float scaleFactorZ = scaling.Y * zscale;

	VSMatrix objectToWorldMatrix;
	objectToWorldMatrix.loadIdentity();

	// Model space => World space
	objectToWorldMatrix.translate(translation.X, translation.Z, translation.Y);

	// consider the pixel stretching. For non-voxels this must be factored out here
	float stretch = 1.f;

	// [MK] distortions might happen depending on when the pixel stretch is compensated for
	// so we make the "undistorted" behavior opt-in
	if ((flags & MDL_CORRECTPIXELSTRETCH) && modelIDs.Size() > 0)
	{
		stretch = (modelIDs[0] >= 0 ? Models[modelIDs[0]]->getAspectFactor(Level->info->pixelstretch) : 1.f) / Level->info->pixelstretch;
		objectToWorldMatrix.scale(1, stretch, 1);
	}

	bool rotating_xzy = (flags & MDL_ROTATING) && (flags & MDL_FIXROTATING);
	bool rotating_xyz = (flags & MDL_ROTATING) && !(flags & MDL_FIXROTATING);

	// Applying model transformations:
	// 1) Applying actor angle, pitch and roll to the model
	if (flags & MDL_USEROTATIONCENTER)
	{
		objectToWorldMatrix.translate(rotationCenterX, rotationCenterZ/stretch, rotationCenterY);

		objectToWorldMatrix.rotate(-rotation.Yaw.Degrees(), 0, 1, 0);
		objectToWorldMatrix.rotate(rotation.Pitch.Degrees(), 0, 0, 1);
		objectToWorldMatrix.rotate(-rotation.Roll.Degrees(), 1, 0, 0);

		// 2) Applying Doomsday like rotation of the weapon pickup models
		// The rotation angle is based on the elapsed time.
		if(rotating_xzy)
		{
			objectToWorldMatrix.rotate(rotateOffset, xrotate, yrotate, zrotate);
		}

		objectToWorldMatrix.translate(-rotationCenterX, -rotationCenterZ/stretch, -rotationCenterY);

		if(rotating_xyz)
		{
			objectToWorldMatrix.translate(rotationCenterX, rotationCenterY/stretch, rotationCenterZ);
			objectToWorldMatrix.rotate(rotateOffset, xrotate, yrotate, zrotate);
			objectToWorldMatrix.translate(-rotationCenterX, -rotationCenterY/stretch, -rotationCenterZ);
		}
	}
	else
	{
		objectToWorldMatrix.rotate(-rotation.Yaw.Degrees(), 0, 1, 0);
		objectToWorldMatrix.rotate(rotation.Pitch.Degrees(), 0, 0, 1);
		objectToWorldMatrix.rotate(-rotation.Roll.Degrees(), 1, 0, 0);

		// 2) Applying Doomsday like rotation of the weapon pickup models
		// The rotation angle is based on the elapsed time.
		if(rotating_xzy)
		{
			objectToWorldMatrix.translate(rotationCenterX, rotationCenterZ/stretch, rotationCenterY);
			objectToWorldMatrix.rotate(rotateOffset, xrotate, yrotate, zrotate);
			objectToWorldMatrix.translate(-rotationCenterX, -rotationCenterZ/stretch, -rotationCenterY);
		}
		else if(rotating_xyz)
		{
			objectToWorldMatrix.translate(rotationCenterX, rotationCenterY/stretch, rotationCenterZ);
			objectToWorldMatrix.rotate(rotateOffset, xrotate, yrotate, zrotate);
			objectToWorldMatrix.translate(-rotationCenterX, -rotationCenterY/stretch, -rotationCenterZ);
		}
	}

	// 3) Scaling model.
	objectToWorldMatrix.scale(scaleFactorX, scaleFactorZ, scaleFactorY);

	// 4) Aplying model offsets (model offsets do not depend on model scalings).
	objectToWorldMatrix.translate(xoffset / xscale, zoffset / (zscale*stretch), yoffset / yscale);

	// 5) Applying model rotations.
	objectToWorldMatrix.rotate(-angleoffset, 0, 1, 0);
	objectToWorldMatrix.rotate(pitchoffset, 0, 0, 1);
	objectToWorldMatrix.rotate(-rolloffset, 1, 0, 0);

	if (!(flags & MDL_CORRECTPIXELSTRETCH) && modelIDs.Size() > 0)
	{
		stretch = (modelIDs[0] >= 0 ? Models[modelIDs[0]]->getAspectFactor(Level->info->pixelstretch) : 1.f) / Level->info->pixelstretch;
		objectToWorldMatrix.scale(1, stretch, 1);
	}

	return objectToWorldMatrix;
}

void RenderHUDModel(FModelRenderer *renderer, DPSprite *psp, FVector3 translation, FVector3 rotation, FVector3 rotation_pivot, FSpriteModelFrame *smf, double ticFrac)
{
	AActor * playermo = players[consoleplayer].camera;

	int smf_flags = smf->getFlags(psp->Caller->modelData);

	// [BB] No model found for this sprite, so we can't render anything.
	if (smf == nullptr)
		return;

	// The model position and orientation has to be drawn independently from the position of the player,
	// but we need to position it correctly in the world for light to work properly.
	VSMatrix objectToWorldMatrix = renderer->GetViewToWorldMatrix();

	float fovscale = 1.0f;
	if (smf->viewModelFOV <= 0.0f)
	{
		if (smf->viewModelFOV < 0.0f)
			fovscale = 1.0f / fabs(smf->viewModelFOV);

		// [Nash] Optional scale weapon FOV
		if (smf_flags & MDL_SCALEWEAPONFOV)
		{
			float newScale = tan(players[consoleplayer].DesiredFOV * (0.5f * M_PI / 180.f));
			newScale = 1.f + (newScale - 1.f) * cl_scaleweaponfov;
			fovscale *= newScale;
		}
	}
	else if (players[consoleplayer].DesiredFOV != smf->viewModelFOV)
	{
		fovscale = tan(players[consoleplayer].DesiredFOV * (0.5f * M_PI / 180.f)) / tan(smf->viewModelFOV * (0.5f * M_PI / 180.f));
	}

	// Scaling model (y scale for a sprite means height, i.e. z in the world!).
	objectToWorldMatrix.scale(smf->xscale, smf->zscale, smf->yscale / fovscale);

	// Aplying model offsets (model offsets do not depend on model scalings).
	objectToWorldMatrix.translate(smf->xoffset / smf->xscale, smf->zoffset / smf->zscale, smf->yoffset / smf->yscale);

	// [BB] Weapon bob, very similar to the normal Doom weapon bob.



	objectToWorldMatrix.translate(rotation_pivot.X, rotation_pivot.Y, rotation_pivot.Z);

	objectToWorldMatrix.rotate(rotation.X, 0, 1, 0);
	objectToWorldMatrix.rotate(rotation.Y, 1, 0, 0);
	objectToWorldMatrix.rotate(rotation.Z, 0, 0, 1);

	objectToWorldMatrix.translate(-rotation_pivot.X, -rotation_pivot.Y, -rotation_pivot.Z);

	objectToWorldMatrix.translate(translation.X, translation.Y, translation.Z);


	// [BB] For some reason the jDoom models need to be rotated.
	objectToWorldMatrix.rotate(90.f, 0, 1, 0);

	// Applying angleoffset, pitchoffset, rolloffset.
	objectToWorldMatrix.rotate(-smf->angleoffset, 0, 1, 0);
	objectToWorldMatrix.rotate(smf->pitchoffset, 0, 0, 1);
	objectToWorldMatrix.rotate(-smf->rolloffset, 1, 0, 0);

	float orientation = smf->xscale * smf->yscale * smf->zscale;

	renderer->BeginDrawHUDModel(playermo->RenderStyle, objectToWorldMatrix, orientation < 0, smf_flags);
	auto trans = psp->GetTranslation();
	if ((psp->Flags & PSPF_PLAYERTRANSLATED)) trans = psp->Owner->mo->Translation;

	RenderFrameModels(renderer, playermo->Level, smf, psp->GetState(), psp->GetTics(), ticFrac, trans, psp->Caller);
	renderer->EndDrawHUDModel(playermo->RenderStyle, smf_flags);
}

double getCurrentFrame(const ModelAnim &anim, double tic, bool *looped)
{
	if(anim.framerate <= 0) return anim.startFrame;

	double frame = ((tic - anim.startTic) / GameTicRate) * anim.framerate; // position in frames

	double duration = double(anim.lastFrame) - anim.startFrame;

	if((anim.flags & MODELANIM_LOOP) && frame >= duration)
	{
		if(looped) *looped = true;
		frame = frame - duration;
		return fmod(frame, anim.lastFrame - anim.loopFrame) + anim.loopFrame;
	}
	else
	{
		return min(frame, duration) + anim.startFrame;
	}
}

void calcFrame(const ModelAnim &anim, double tic, ModelAnimFrameInterp &inter)
{
	bool looped = false;

	double frame = getCurrentFrame(anim, tic, &looped);

	inter.frame1 = int(floor(frame));

	inter.inter = frame - inter.frame1;

	inter.frame2 = int(ceil(frame));

	int startFrame = (looped ? anim.loopFrame : anim.startFrame);

	if(inter.frame1 < startFrame) inter.frame1 = anim.lastFrame;
	if(inter.frame2 > anim.lastFrame) inter.frame2 = startFrame;
}

void calcFrames(const ModelAnim &curAnim, double tic, ModelAnimFrameInterp &to, float &inter)
{
	if(curAnim.startTic > tic)
	{
		inter = (tic - (curAnim.startTic - curAnim.switchOffset)) / curAnim.switchOffset;

		calcFrame(curAnim, curAnim.startTic, to);
	}
	else
	{
		inter = -1.0f;
		calcFrame(curAnim, tic, to);
	}
}

CalcModelFrameInfo CalcModelFrame(FLevelLocals *Level, const FSpriteModelFrame *smf, const FState *curState, const int curTics, DActorModelData* data, AActor* actor, bool is_decoupled, double tic, double ticFrac)
{
	// [BB] Frame interpolation: Find the FSpriteModelFrame smfNext which follows after smf in the animation
	// and the scalar value inter ( element of [0,1) ), both necessary to determine the interpolated frame.

	int smf_flags = smf->getFlags(data);

	const FSpriteModelFrame * smfNext = nullptr;
	float inter = 0.;

	ModelAnimFrameInterp decoupled_frame;
	ModelAnimFrame * decoupled_frame_prev = nullptr;

	// if prev_frame == -1: interpolate(main_frame, next_frame, inter), else: interpolate(interpolate(main_prev_frame, main_frame, inter_main), interpolate(next_prev_frame, next_frame, inter_next), inter)
	// 4-way interpolation is needed to interpolate animation switches between animations that aren't 35hz

	if(is_decoupled)
	{
		smfNext = smf = &BaseSpriteModelFrames[(data != nullptr && data->modelDef != nullptr) ? data->modelDef : actor->GetClass()];
		if(data && !(data->anims.curAnim.flags & MODELANIM_NONE))
		{
			calcFrames(data->anims.curAnim, tic, decoupled_frame, inter);
			decoupled_frame_prev = &data->anims.prevAnim;
		}
	}
	else if (gl_interpolate_model_frames && !(smf_flags & MDL_NOINTERPOLATION))
	{
		FState *nextState = curState->GetNextState();
		if (curState != nextState && nextState)
		{
			// [BB] To interpolate at more than 35 fps we take tic fractions into account.
			float ticFraction = 0.;
			// [BB] In case the tic counter is frozen we have to leave ticFraction at zero.
			if (!WorldPaused(true) && !Level->isFrozen())
			{
				ticFraction = ticFrac;
			}

			inter = static_cast<double>(curState->Tics - curTics + ticFraction) / static_cast<double>(curState->Tics);

			// [BB] For some actors (e.g. ZPoisonShroom) spr->actor->tics can be bigger than curState->Tics.
			// In this case inter is negative and we need to set it to zero.
			if (curState->Tics < curTics)
				inter = 0.;
			else
			{
				// [BB] Workaround for actors that use the same frame twice in a row.
				// Most of the standard Doom monsters do this in their see state.
				if ((smf_flags & MDL_INTERPOLATEDOUBLEDFRAMES))
				{
					const FState *prevState = curState - 1;
					if ((curState->sprite == prevState->sprite) && (curState->Frame == prevState->Frame))
					{
						inter /= 2.;
						inter += 0.5;
					}
					if (nextState && ((curState->sprite == nextState->sprite) && (curState->Frame == nextState->Frame)))
					{
						inter /= 2.;
						nextState = nextState->GetNextState();
					}
				}
				if (nextState && inter != 0.0)
					smfNext = FindModelFrame(actor, nextState->sprite, nextState->Frame, false);
			}
		}
	}

	unsigned modelsamount = smf->modelsAmount;
	//[SM] - if we added any models for the frame to also render, then we also need to update modelsAmount for this smf
	if (data != nullptr)
	{
		if (data->models.Size() > modelsamount)
			modelsamount = data->models.Size();
	}

	return
	{
		smf_flags,
		smfNext,
		inter,
		is_decoupled,
		decoupled_frame,
		decoupled_frame_prev,
		modelsamount
	};
}

bool CalcModelOverrides(int i, const FSpriteModelFrame *smf, DActorModelData* data, const CalcModelFrameInfo &info, ModelDrawInfo &out, bool is_decoupled)
{
	//reset drawinfo
	out.modelid = -1;
	out.animationid = -1;
	out.modelframe = -1;
	out.modelframenext = -1;
	out.skinid.SetNull();
	out.surfaceskinids.Clear();

	if (data)
	{
		//modelID
		if (data->models.SSize() > i && data->models[i].modelID >= 0)
		{
			out.modelid = data->models[i].modelID;
		}
		else if(data->models.SSize() > i && data->models[i].modelID == -2)
		{
			return false;
		}
		else if(smf->modelsAmount > i)
		{
			out.modelid = smf->modelIDs[i];
		}

		//animationID
		if (data->animationIDs.SSize() > i && data->animationIDs[i] >= 0)
		{
			out.animationid = data->animationIDs[i];
		}
		else if(smf->modelsAmount > i)
		{
			out.animationid = smf->animationIDs[i];
		}
		if(!is_decoupled)
		{
			//modelFrame
			if (data->modelFrameGenerators.SSize() > i
				&& (unsigned)data->modelFrameGenerators[i] < info.modelsamount
				&& smf->modelframes[data->modelFrameGenerators[i]] >= 0
				) {
				out.modelframe = smf->modelframes[data->modelFrameGenerators[i]];

				if (info.smfNext)
				{
					if(info.smfNext->modelframes[data->modelFrameGenerators[i]] >= 0)
					{
						out.modelframenext = info.smfNext->modelframes[data->modelFrameGenerators[i]];
					}
					else
					{
						out.modelframenext = info.smfNext->modelframes[i];
					}
				}
			}
			else if(smf->modelsAmount > i)
			{
				out.modelframe = smf->modelframes[i];
				if (info.smfNext) out.modelframenext = info.smfNext->modelframes[i];
			}
		}

		//skinID
		if (data->skinIDs.SSize() > i && data->skinIDs[i].isValid())
		{
			out.skinid = data->skinIDs[i];
		}
		else if(smf->modelsAmount > i)
		{
			out.skinid = smf->skinIDs[i];
		}

		//surfaceSkinIDs
		if(data->models.SSize() > i && data->models[i].surfaceSkinIDs.SSize() > 0)
		{
			unsigned sz1 = smf->surfaceskinIDs.Size();
			unsigned sz2 = data->models[i].surfaceSkinIDs.Size();
			unsigned start = i * MD3_MAX_SURFACES;

			out.surfaceskinids = data->models[i].surfaceSkinIDs;
			out.surfaceskinids.Resize(MD3_MAX_SURFACES);

			for (unsigned surface = 0; surface < MD3_MAX_SURFACES; surface++)
			{
				if (sz2 > surface && (data->models[i].surfaceSkinIDs[surface].isValid()))
				{
					continue;
				}
				if((surface + start) < sz1)
				{
					out.surfaceskinids[surface] = smf->surfaceskinIDs[surface + start];
				}
				else
				{
					out.surfaceskinids[surface].SetNull();
				}
			}
		}
	}
	else
	{
		out.modelid = smf->modelIDs[i];
		out.animationid = smf->animationIDs[i];
		out.modelframe = smf->modelframes[i];
		if (info.smfNext) out.modelframenext = info.smfNext->modelframes[i];
		out.skinid = smf->skinIDs[i];
	}

	return (out.modelid >= 0 && out.modelid < Models.SSize());
}


const TArray<VSMatrix> * ProcessModelFrame(FModel * animation, bool nextFrame, int i, const FSpriteModelFrame *smf, DActorModelData* modelData, const CalcModelFrameInfo &frameinfo, ModelDrawInfo &drawinfo, bool is_decoupled, double tic, BoneInfo *out)
{
	const TArray<TRS>* animationData = nullptr;

	if (drawinfo.animationid >= 0)
	{
		animation = Models[drawinfo.animationid];
		animationData = animation->AttachAnimationData();
	}

	const TArray<VSMatrix> *boneData = nullptr;

	if(is_decoupled)
	{
		if(frameinfo.decoupled_frame.frame1 >= 0)
		{
			boneData = animation->CalculateBones(
				frameinfo.decoupled_frame_prev ? *frameinfo.decoupled_frame_prev : nullptr,
				frameinfo.decoupled_frame,
				frameinfo.inter,
				animationData,
				(modelData && modelData->modelBoneOverrides.SSize() > i)
				? &modelData->modelBoneOverrides[i]
				: nullptr,
				out,
				tic);
		}
		else
		{
			boneData = animation->CalculateBonesOnlyOffsets(
				(modelData && modelData->modelBoneOverrides.SSize() > i)
				? &modelData->modelBoneOverrides[i]
				: nullptr,
				out,
				tic);
		}
	}
	else
	{
		boneData = animation->CalculateBones(
			nullptr,
			{
				nextFrame ? frameinfo.inter : -1.0f,
				drawinfo.modelframe,
				drawinfo.modelframenext
			},
			-1.0f,
			animationData,
			(modelData && modelData->modelBoneOverrides.SSize() > i)
			? &modelData->modelBoneOverrides[i]
			: nullptr,
			out,
			tic);
	}

	return boneData;
}

static inline void RenderModelFrame(FModelRenderer *renderer, int i, const FSpriteModelFrame *smf, DActorModelData* modelData, const CalcModelFrameInfo &frameinfo, ModelDrawInfo &drawinfo, bool is_decoupled, double tic, FTranslationID translation, int &boneStartingPosition, bool &evaluatedSingle, AActor* actor)
{
	FModel * mdl = Models[drawinfo.modelid];
	auto tex = drawinfo.skinid.isValid() ? TexMan.GetGameTexture(drawinfo.skinid, true) : nullptr;
	mdl->BuildVertexBuffer(renderer);

	auto ssidp = drawinfo.surfaceskinids.Size() > 0 ? drawinfo.surfaceskinids.Data() : (((i * MD3_MAX_SURFACES) < smf->surfaceskinIDs.SSize()) ? &smf->surfaceskinIDs[i * MD3_MAX_SURFACES] : nullptr);

	bool nextFrame = frameinfo.smfNext && drawinfo.modelframe != drawinfo.modelframenext;

		// [Jay] while per-model animations aren't done, DECOUPLEDANIMATIONS does the same as MODELSAREATTACHMENTS
	if (!evaluatedSingle)
	{ // [Jay] TODO per-model decoupled animations
		bool hasCache = false;

		if (modelData && modelData->cachedBoneFrame == screen->mBoneCacheGeneration &&
		    modelData->cachedBoneStartPos.SSize() > i && modelData->cachedBoneStartPos[i] >= 0)
		{
			boneStartingPosition = modelData->cachedBoneStartPos[i];
			hasCache = true;
		}

		if (!hasCache)
		{
			const TArray<VSMatrix> *boneData = ProcessModelFrame(mdl, nextFrame, i, smf, modelData, frameinfo, drawinfo, is_decoupled, tic, nullptr);
			if (frameinfo.smf_flags & MDL_MODELSAREATTACHMENTS || is_decoupled)
			{
				if (!boneData && is_decoupled)
				{
					boneData = mdl->CalculateBonesOnlyOffsets((modelData && modelData->modelBoneOverrides.SSize() > i) ? &modelData->modelBoneOverrides[i] : nullptr, nullptr, tic);
				}
				evaluatedSingle = true;
			}

			boneStartingPosition = boneData ? screen->mBones->UploadBones(*boneData) : -1;

			if (modelData && modelData->cachedBoneStartPos.SSize() > i && modelData->cachedBoneStartPos[i] >= 0)
			{
				modelData->cachedBoneFrame       = screen->mBoneCacheGeneration;
				modelData->cachedBoneStartPos[i] = boneStartingPosition;
			}
		}
	}

	mdl->RenderFrame(renderer, tex, drawinfo.modelframe, nextFrame ? drawinfo.modelframenext : drawinfo.modelframe, nextFrame ? frameinfo.inter : -1.f, translation, ssidp, boneStartingPosition, actor);
}

void RenderFrameModels(FModelRenderer *renderer, FLevelLocals *Level, const FSpriteModelFrame *smf, const FState *curState, int curTics, double ticFrac, FTranslationID translation, AActor* actor)
{
	
	double tic = actor->GetModelTimer();
	if (!WorldPaused(true) && !actor->isFrozen())
	{
		tic += ticFrac;
	}

	bool is_decoupled = (actor->flags9 & MF9_DECOUPLEDANIMATIONS);

	DActorModelData* modelData = actor ? actor->modelData.ForceGet() : nullptr;

	CalcModelFrameInfo frameinfo = CalcModelFrame(Level, smf, curState, curTics, modelData, actor, is_decoupled, tic, ticFrac);
	ModelDrawInfo drawinfo;

	if (modelData)
		modelData->cachedBoneStartPos.Resize(frameinfo.modelsamount);

	int boneStartingPosition = -1;
	bool evaluatedSingle = false;

	for (unsigned i = 0; i < frameinfo.modelsamount; i++)
	{
		if (CalcModelOverrides(i, smf, modelData, frameinfo, drawinfo, is_decoupled))
		{
			RenderModelFrame(renderer, i, smf, modelData, frameinfo, drawinfo, is_decoupled, tic, translation, boneStartingPosition, evaluatedSingle, actor);
		}
	}
}


static TArray<int> SpriteModelHash;
//TArray<FStateModelFrame> StateModelFrames;

//===========================================================================
//
// InitModels
//
//===========================================================================

void ParseModelDefLump(int Lump);

void InitModels()
{
	Models.DeleteAndClear();
	SpriteModelFrames.Clear();
	SpriteModelHash.Clear();

	// First, create models for each voxel
	for (unsigned i = 0; i < Voxels.Size(); i++)
	{
		FVoxelModel *md = new FVoxelModel(Voxels[i], false);
		Voxels[i]->VoxelIndex = Models.Push(md);
	}
	// now create GL model frames for the voxeldefs
	for (unsigned i = 0; i < VoxelDefs.Size(); i++)
	{
		FVoxelModel *md = (FVoxelModel*)Models[VoxelDefs[i]->Voxel->VoxelIndex];
		FSpriteModelFrame smf;
		memset((void*)&smf, 0, sizeof(smf));
		smf.isVoxel = true;
		smf.modelsAmount = 1;
		smf.modelframes.Alloc(1);
		smf.modelframes[0] = -1;
		smf.modelIDs.Alloc(1);
		smf.modelIDs[0] = VoxelDefs[i]->Voxel->VoxelIndex;
		smf.skinIDs.Alloc(1);
		smf.skinIDs[0] = md->GetPaletteTexture();
		smf.animationIDs.Alloc(1);
		smf.animationIDs[0] = -1;
		smf.xscale = smf.yscale = smf.zscale = VoxelDefs[i]->Scale;
		smf.angleoffset = VoxelDefs[i]->AngleOffset.Degrees();
		smf.xoffset = VoxelDefs[i]->xoffset;
		smf.yoffset = VoxelDefs[i]->yoffset;
		smf.zoffset = VoxelDefs[i]->zoffset;
		// this helps catching uninitialized data.
		assert(VoxelDefs[i]->PitchFromMomentum == true || VoxelDefs[i]->PitchFromMomentum == false);
		if (VoxelDefs[i]->PitchFromMomentum) smf.flags |= MDL_PITCHFROMMOMENTUM;
		if (VoxelDefs[i]->UseActorPitch) smf.flags |= MDL_USEACTORPITCH;
		if (VoxelDefs[i]->UseActorRoll) smf.flags |= MDL_USEACTORROLL;
		if (VoxelDefs[i]->PlacedSpin != 0)
		{
			smf.yrotate = 1.f;
			smf.rotationSpeed = VoxelDefs[i]->PlacedSpin / 55.55f;
			smf.flags |= MDL_ROTATING;
		}
		VoxelDefs[i]->VoxeldefIndex = SpriteModelFrames.Push(smf);
		if (VoxelDefs[i]->PlacedSpin != VoxelDefs[i]->DroppedSpin)
		{
			if (VoxelDefs[i]->DroppedSpin != 0)
			{
				smf.yrotate = 1.f;
				smf.rotationSpeed = VoxelDefs[i]->DroppedSpin / 55.55f;
				smf.flags |= MDL_ROTATING;
			}
			else
			{
				smf.yrotate = 0;
				smf.rotationSpeed = 0;
				smf.flags &= ~MDL_ROTATING;
			}
			SpriteModelFrames.Push(smf);
		}
	}

	int Lump;
	int lastLump = 0;
	while ((Lump = fileSystem.FindLump("MODELDEF", &lastLump)) != -1)
	{
		ParseModelDefLump(Lump);
	}

	// create a hash table for quick access
	SpriteModelHash.Resize(SpriteModelFrames.Size ());
	memset(SpriteModelHash.Data(), 0xff, SpriteModelFrames.Size () * sizeof(int));

	for (unsigned int i = 0; i < SpriteModelFrames.Size (); i++)
	{
		int j = ModelFrameHash(&SpriteModelFrames[i]) % SpriteModelFrames.Size ();

		SpriteModelFrames[i].hashnext = SpriteModelHash[j];
		SpriteModelHash[j]=i;
	}
}

void ParseModelDefLump(int Lump)
{
	FScanner sc(Lump);
	while (sc.GetString())
	{
		if (sc.Compare("model"))
		{
			int index, surface;
			FString path = "";
			sc.MustGetString();

			FSpriteModelFrame smf;
			memset((void*)&smf, 0, sizeof(smf));
			smf.xscale=smf.yscale=smf.zscale=1.f;

			auto type = PClass::FindClass(sc.String);
			if (!type || type->Defaults == nullptr)
			{
				sc.ScriptError("MODELDEF: Unknown actor type '%s'\n", sc.String);
			}
			smf.type = type;
			FScanner::SavedPos scPos = sc.SavePos();
			sc.MustGetStringName("{");
			while (!sc.CheckString("}"))
			{
				sc.MustGetString();
				if (sc.Compare("model"))
				{
					sc.MustGetNumber();
					index = sc.Number;
					if (index < 0)
					{
						sc.ScriptError("Model index must be 0 or greater in %s", type->TypeName.GetChars());
					}
					smf.modelsAmount = index + 1;
				}
			}
			//Make sure modelsAmount is at least equal to MIN_MODELS(4) to ensure compatibility with old mods
			if (smf.modelsAmount < MIN_MODELS)
			{
				smf.modelsAmount = MIN_MODELS;
			}

			const auto initArray = [](auto& array, const unsigned count, const auto value)
			{
				array.Alloc(count);
				std::fill(array.begin(), array.end(), value);
			};

			initArray(smf.modelIDs, smf.modelsAmount, -1);
			initArray(smf.skinIDs, smf.modelsAmount, FNullTextureID());
			initArray(smf.surfaceskinIDs, smf.modelsAmount * MD3_MAX_SURFACES, FNullTextureID());
			initArray(smf.animationIDs, smf.modelsAmount, -1);
			initArray(smf.modelframes, smf.modelsAmount, 0);

			sc.RestorePos(scPos);
			sc.MustGetStringName("{");
			while (!sc.CheckString("}"))
			{
				sc.MustGetString();
				if (sc.Compare("path"))
				{
					sc.MustGetString();
					FixPathSeperator(sc.String);
					path = sc.String;
					if (path.IsNotEmpty() && path[(int)path.Len()-1]!='/') path+='/';
				}
				else if (sc.Compare("model"))
				{
					sc.MustGetNumber();
					index = sc.Number;
					if (index < 0)
					{
						sc.ScriptError("Model index must be 0 or greater in %s", type->TypeName.GetChars());
					}
					else if (index >= smf.modelsAmount)
					{
						sc.ScriptError("Too many models in %s", type->TypeName.GetChars());
					}
					sc.MustGetString();
					FixPathSeperator(sc.String);
					smf.modelIDs[index] = FindModel(path.GetChars(), sc.String);
					if (smf.modelIDs[index] == -1)
					{
						Printf("%s: model not found in %s\n", sc.String, path.GetChars());
					}
				}
				else if (sc.Compare("animation"))
				{
					sc.MustGetNumber();
					index = sc.Number;
					if (index < 0)
					{
						sc.ScriptError("Animation index must be 0 or greater in %s", type->TypeName.GetChars());
					}
					else if (index >= smf.modelsAmount)
					{
						sc.ScriptError("Too many models in %s", type->TypeName.GetChars());
					}
					sc.MustGetString();
					FixPathSeperator(sc.String);
					smf.animationIDs[index] = FindModel(path.GetChars(), sc.String);
					if (smf.animationIDs[index] == -1)
					{
						Printf("%s: animation model not found in %s\n", sc.String, path.GetChars());
					}
				}
				else if (sc.Compare("scale"))
				{
					sc.MustGetFloat();
					smf.xscale = sc.Float;
					sc.MustGetFloat();
					smf.yscale = sc.Float;
					sc.MustGetFloat();
					smf.zscale = sc.Float;
				}
				// [BB] Added zoffset reading.
				// Now it must be considered deprecated.
				else if (sc.Compare("zoffset"))
				{
					sc.MustGetFloat();
					smf.zoffset=sc.Float;
				}
				// Offset reading.
				else if (sc.Compare("offset"))
				{
					sc.MustGetFloat();
					smf.xoffset = sc.Float;
					sc.MustGetFloat();
					smf.yoffset = sc.Float;
					sc.MustGetFloat();
					smf.zoffset = sc.Float;
				}
				// angleoffset, pitchoffset and rolloffset reading.
				else if (sc.Compare("angleoffset"))
				{
					sc.MustGetFloat();
					smf.angleoffset = sc.Float;
				}
				else if (sc.Compare("pitchoffset"))
				{
					sc.MustGetFloat();
					smf.pitchoffset = sc.Float;
				}
				else if (sc.Compare("rolloffset"))
				{
					sc.MustGetFloat();
					smf.rolloffset = sc.Float;
				}
				// [BB] Added model flags reading.
				else if (sc.Compare("ignoretranslation"))
				{
					smf.flags |= MDL_IGNORETRANSLATION;
				}
				else if (sc.Compare("pitchfrommomentum"))
				{
					smf.flags |= MDL_PITCHFROMMOMENTUM;
				}
				else if (sc.Compare("inheritactorpitch"))
				{
					smf.flags |= MDL_USEACTORPITCH | MDL_BADROTATION;
				}
				else if (sc.Compare("inheritactorroll"))
				{
					smf.flags |= MDL_USEACTORROLL;
				}
				else if (sc.Compare("useactorpitch"))
				{
					smf.flags |= MDL_USEACTORPITCH;
				}
				else if (sc.Compare("useactorroll"))
				{
					smf.flags |= MDL_USEACTORROLL;
				}
				else if (sc.Compare("noperpixellighting"))
				{
					smf.flags |= MDL_NOPERPIXELLIGHTING;
				}
				else if (sc.Compare("scaleweaponfov"))
				{
					smf.flags |= MDL_SCALEWEAPONFOV;
				}
				else if (sc.Compare("modelsareattachments"))
				{
					smf.flags |= MDL_MODELSAREATTACHMENTS;
				}
				else if (sc.Compare("viewmodelfov"))
				{
					sc.MustGetFloat();
					smf.viewModelFOV = sc.Float;
					if (smf.viewModelFOV > 0.0f)
						smf.viewModelFOV = min<float>(smf.viewModelFOV, 175.0f);
				}
				else if (sc.Compare("rotating"))
				{
					smf.flags |= MDL_ROTATING;
					smf.xrotate = 0.;
					smf.yrotate = 1.;
					smf.zrotate = 0.;
					smf.rotationCenterX = 0.;
					smf.rotationCenterY = 0.;
					smf.rotationCenterZ = 0.;
					smf.rotationSpeed = 1.;
				}
				else if (sc.Compare("fix-rotating"))
				{
					smf.flags |= MDL_FIXROTATING;
				}
				else if (sc.Compare("rotation-speed"))
				{
					sc.MustGetFloat();
					smf.rotationSpeed = sc.Float;
				}
				else if (sc.Compare("rotation-vector"))
				{
					sc.MustGetFloat();
					smf.xrotate = sc.Float;
					sc.MustGetFloat();
					smf.yrotate = sc.Float;
					sc.MustGetFloat();
					smf.zrotate = sc.Float;
				}
				else if (sc.Compare("rotation-center"))
				{
					sc.MustGetFloat();
					smf.rotationCenterX = sc.Float;
					sc.MustGetFloat();
					smf.rotationCenterY = sc.Float;
					sc.MustGetFloat();
					smf.rotationCenterZ = sc.Float;
				}
				else if (sc.Compare("interpolatedoubledframes"))
				{
					smf.flags |= MDL_INTERPOLATEDOUBLEDFRAMES;
				}
				else if (sc.Compare("nointerpolation"))
				{
					smf.flags |= MDL_NOINTERPOLATION;
				}
				else if (sc.Compare("skin"))
				{
					sc.MustGetNumber();
					index=sc.Number;
					if (index<0 || index>= smf.modelsAmount)
					{
						sc.ScriptError("Too many models in %s", type->TypeName.GetChars());
					}
					sc.MustGetString();
					FixPathSeperator(sc.String);
					if (sc.Compare(""))
					{
						smf.skinIDs[index]=FNullTextureID();
					}
					else
					{
						smf.skinIDs[index] = LoadSkin(path.GetChars(), sc.String);
						if (!smf.skinIDs[index].isValid())
						{
							Printf("Skin '%s' not found in '%s'\n",
								sc.String, type->TypeName.GetChars());
						}
					}
				}
				else if (sc.Compare("surfaceskin"))
				{
					sc.MustGetNumber();
					index = sc.Number;
					sc.MustGetNumber();
					surface = sc.Number;

					if (index<0 || index >= smf.modelsAmount)
					{
						sc.ScriptError("Too many models in %s", type->TypeName.GetChars());
					}

					if (surface<0 || surface >= MD3_MAX_SURFACES)
					{
						sc.ScriptError("Invalid MD3 Surface %d in %s", MD3_MAX_SURFACES, type->TypeName.GetChars());
					}

					sc.MustGetString();
					FixPathSeperator(sc.String);
					int ssIndex = surface + index * MD3_MAX_SURFACES;
					if (sc.Compare(""))
					{
						smf.surfaceskinIDs[ssIndex] = FNullTextureID();
					}
					else
					{
						smf.surfaceskinIDs[ssIndex] = LoadSkin(path.GetChars(), sc.String);
						if (!smf.surfaceskinIDs[ssIndex].isValid())
						{
							Printf("Surface Skin '%s' not found in '%s'\n",
								sc.String, type->TypeName.GetChars());
						}
					}
				}
				else if (sc.Compare("baseframe"))
				{
					FSpriteModelFrame *smfp = &BaseSpriteModelFrames.Insert(type, smf);
					for(int modelID : smf.modelIDs)
					{
						if(modelID >= 0)
							Models[modelID]->baseFrame = smfp;
					}
					GetDefaultByType(type)->hasmodel = true;
				}
				else if (sc.Compare("frameindex") || sc.Compare("frame"))
				{
					bool isframe=!!sc.Compare("frame");

					sc.MustGetString();
					smf.sprite = -1;
					for (int i = 0; i < (int)sprites.Size (); ++i)
					{
						if (strnicmp (sprites[i].name, sc.String, 4) == 0)
						{
							if (sprites[i].numframes==0)
							{
								//sc.ScriptError("Sprite %s has no frames", sc.String);
							}
							smf.sprite = i;
							break;
						}
					}
					if (smf.sprite==-1)
					{
						sc.ScriptError("Unknown sprite %s in model definition for %s", sc.String, type->TypeName.GetChars());
					}

					sc.MustGetString();
					FString framechars = sc.String;

					sc.MustGetNumber();
					index=sc.Number;
					if (index<0 || index>= smf.modelsAmount)
					{
						sc.ScriptError("Too many models in %s", type->TypeName.GetChars());
					}
					if (isframe)
					{
						sc.MustGetString();
						if (smf.modelIDs[index] >= 0)
						{
							FModel *model = Models[smf.modelIDs[index]];
							if (smf.animationIDs[index] >= 0)
							{
								model = Models[smf.animationIDs[index]];
							}
							smf.modelframes[index] = model->FindFrame(sc.String);
							if (smf.modelframes[index]==-1) sc.ScriptError("Unknown frame '%s' in %s", sc.String, type->TypeName.GetChars());
						}
						else smf.modelframes[index] = -1;
					}
					else
					{
						sc.MustGetNumber();
						smf.modelframes[index] = sc.Number;
					}

					for (int i = 0; i < static_cast<int>(framechars.Len()) && framechars[i] > 0; i++)
					{
						char map[29]={0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0};
						int c = toupper(framechars[i])-'A';

						if (c<0 || c>=29)
						{
							sc.ScriptError("Invalid frame character %c found", c+'A');
						}
						if (map[c]) continue;
						smf.frame=c;
						SpriteModelFrames.Push(smf);
						GetDefaultByType(type)->hasmodel = true;
						map[c]=1;
					}
				}
				else if (sc.Compare("dontcullbackfaces"))
				{
					smf.flags |= MDL_DONTCULLBACKFACES;
				}
				else if (sc.Compare("userotationcenter"))
				{
					smf.flags |= MDL_USEROTATIONCENTER;
					smf.rotationCenterX = 0.;
					smf.rotationCenterY = 0.;
					smf.rotationCenterZ = 0.;
				}
				else if (sc.Compare("correctpixelstretch"))
				{
					smf.flags |= MDL_CORRECTPIXELSTRETCH;
				}
				else if (sc.Compare("forcecullbackfaces"))
				{
					smf.flags |= MDL_FORCECULLBACKFACES;
				}
				else if (sc.Compare("castshadow"))
			{
				smf.flags &= ~MDL_DONTCASTSHADOW;
			}
			else if (sc.Compare("dontcastshadow"))
				{
					smf.flags |= MDL_DONTCASTSHADOW;
				}
				else
				{
					sc.ScriptMessage("Unrecognized string \"%s\"", sc.String);
				}
			}
		}
		else if (sc.Compare("#include"))
		{
			sc.MustGetString();
			// This is not using sc.Open because it can print a more useful error message when done here
			int includelump = fileSystem.CheckNumForFullName(sc.String, true);
			if (includelump == -1)
			{
				if (strcmp(sc.String, "sentinel.modl") != 0) // Gene Tech mod has a broken #include statement
					sc.ScriptError("Lump '%s' not found", sc.String);
			}
			else
			{
				ParseModelDefLump(includelump);
			}
		}
	}
}

//===========================================================================
//
// FindModelFrame
//
//===========================================================================

FSpriteModelFrame * FindModelFrameRaw(const AActor * actorDefaults, const PClass * ti, int sprite, int frame, bool dropped)
{
	if(actorDefaults->hasmodel)
	{
		FSpriteModelFrame smf;

		memset((void*)&smf, 0, sizeof(smf));
		smf.type = ti;
		smf.sprite = sprite;
		smf.frame = frame;

		int hash = SpriteModelHash[ModelFrameHash(&smf) % SpriteModelFrames.Size()];

		while (hash>=0)
		{
			FSpriteModelFrame * smff = &SpriteModelFrames[hash];
			if (smff->type == ti && smff->sprite == sprite && smff->frame == frame) return smff;
			hash = smff->hashnext;
		}
	}

	// Check for voxel replacements
	if (r_drawvoxels)
	{
		spritedef_t *sprdef = &sprites[sprite];
		if (frame < sprdef->numframes)
		{
			spriteframe_t *sprframe = &SpriteFrames[sprdef->spriteframes + frame];
			if (sprframe->Voxel != nullptr)
			{
				int index = sprframe->Voxel->VoxeldefIndex;
				if (dropped && sprframe->Voxel->DroppedSpin != sprframe->Voxel->PlacedSpin) index++;
				return &SpriteModelFrames[index];
			}
		}
	}

	return nullptr;
}

FSpriteModelFrame * FindModelFrame(const PClass * ti, int sprite, int frame, bool dropped)
{
	auto def = GetDefaultByType(ti);

	if (def->hasmodel)
	{
		if(def->flags9 & MF9_DECOUPLEDANIMATIONS)
		{
			FSpriteModelFrame * smf = BaseSpriteModelFrames.CheckKey(ti);
			if(smf) return smf;
		}
	}

	return FindModelFrameRaw(def, ti, sprite, frame, dropped);
}

FSpriteModelFrame * FindModelFrame(const PClass * ti, bool is_decoupled, int sprite, int frame, bool dropped)
{
	if(!ti) return nullptr;

	if(is_decoupled)
	{
		return BaseSpriteModelFrames.CheckKey(ti);
	}
	else
	{
		return FindModelFrameRaw(GetDefaultByType(ti), ti, sprite, frame, dropped);
	}
}

FSpriteModelFrame * FindModelFrame(AActor * thing, int sprite, int frame, bool dropped)
{
	if(!thing) return nullptr;

	return FindModelFrame((thing->modelData != nullptr && thing->modelData->modelDef != nullptr) ? thing->modelData->modelDef : thing->GetClass(), (thing->flags9 & MF9_DECOUPLEDANIMATIONS), sprite, frame, dropped);
}

//===========================================================================
//
// IsHUDModelForPlayerAvailable
//
//===========================================================================

bool IsHUDModelForPlayerAvailable (player_t * player)
{
	if (player == nullptr || player->psprites == nullptr)
		return false;

	// [MK] check that at least one psprite uses models
	for (DPSprite *psp = player->psprites; psp != nullptr && psp->GetID() < PSP_TARGETCENTER; psp = psp->GetNext())
	{
		if ( FindModelFrame(psp->Caller, psp->GetSprite(), psp->GetFrame(), false) != nullptr ) return true;
	}
	return false;
}


unsigned int FSpriteModelFrame::getFlags(class DActorModelData * defs) const
{
	return (defs && defs->flags & MODELDATA_OVERRIDE_FLAGS)? (flags | defs->overrideFlagsSet) & ~(defs->overrideFlagsClear) : flags;
}
