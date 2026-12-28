/*
** voip.zs
**
** Indicador de microfone (voz). As funções nativas (VoipIsTalking, VoipGetGain,
** VoipSetGain) estão declaradas em StatusBarCore e implementadas em
** src/voip/uzdoom_voip.cpp.
**
**---------------------------------------------------------------------------
**
** Copyright 2025-2026 UZDoom Maintainers and Contributors
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
**---------------------------------------------------------------------------
*/

// Ícone no canto inferior esquerdo, acima da barra de status, enquanto o
// microfone local estiver transmitindo (push-to-talk pressionado).
extend class BaseStatusBar
{
	void DrawVoipIndicator()
	{
		if (!VoipIsTalking())
			return;

		int size = 8 * CleanXFac_1;
		int x = 8 * CleanXFac_1;
		int y = GetTopOfStatusBar() - 24 * CleanYFac_1;

		// Ponto vermelho: indica que o microfone está ligado.
		Screen.Dim(Color(255, 40, 40), 1.0, x, y, size, size);

		Screen.DrawText(ScoreboardFont, Font.CR_WHITE, x + size + 4 * CleanXFac_1,
			y - 2 * CleanYFac_1, "MIC", DTA_CleanNoMove_1, true);
	}
}
