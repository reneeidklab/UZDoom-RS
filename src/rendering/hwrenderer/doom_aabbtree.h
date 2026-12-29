/*
** doom_aabbtree.h
**
** AABB-tree used for ray testing
**
**---------------------------------------------------------------------------
**
** Copyright 2017 Magnus Norddahl
** Copyright 2017-2025 GZDoom Maintainers and Contributors
** Copyright 2025-2026 UZDoom Maintainers and Contributors
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
**---------------------------------------------------------------------------
**
*/

#pragma once
#include "hw_aabbtree.h"

struct FLevelLocals;

// Axis aligned bounding box tree used for ray testing treelines.
class DoomLevelAABBTree : public hwrenderer::LevelAABBTree
{
public:
	// Constructs a tree for the current level
	DoomLevelAABBTree(FLevelLocals *lev);
	bool Update() override;
	void SetOccluders(const TArray<hwrenderer::AABBOccluderBox> &boxes) override;

private:
	bool GenerateTree(const FVector2 *centroids, bool dynamicsubtree);

	// Generate a tree node and its children recursively
	int GenerateTreeNode(int *treelines, int num_lines, const FVector2 *centroids, int *work_buffer);
	// Builds a balanced subtree over the occluder line slots first..first+count-1 and returns its node index.
	int BuildOccluderNode(int first, int count);

	TArray<int> mapLines;
	// First treeline index of the actor occluder slots. They come after the level lines.
	int occluderStartLine = 0;
	// Geometry the occluder slots should have after the next Update()
	TArray<hwrenderer::AABBTreeLine> occluderTarget;
	FLevelLocals *Level;
};
