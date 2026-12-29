/*
** fsrcolor.fp
**
** Crops the scene viewport into the FSR input texture.
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

layout(location=0) in vec2 TexCoord;
layout(location=0) out vec4 FragColor;

layout(binding=0) uniform sampler2D ColorTexture;

void main()
{
	vec2 uv = Offset + TexCoord * Scale;
	FragColor = texture(ColorTexture, uv);
}
