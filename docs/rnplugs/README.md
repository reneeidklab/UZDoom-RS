# RNPlugs e RNScript

RNPlugs fornece addons de movimento por classe de jogador. Nenhum addon é ativado nos jogadores existentes. RNScript é uma linguagem declarativa com sintaxe de classes semelhante à do ZScript. O compilador gera ZScript que o motor já carrega normalmente.

## Usar no mod

1. Edite `FnafPlayer.rn`. Remova um bloco de addon para desativá-lo por completo.
2. Execute `python tools/rnscript.py docs/rnplugs/FnafPlayer.rn FnafPlayer.zs` a partir da raiz do repositório. O compilador requer Python 3.
3. Inclua o arquivo gerado no pacote do mod. No `ZSCRIPT` do mod, inclua `#include "FnafPlayer.zs"` após a declaração de versão. Inclua também as classes ZScript de addons próprios antes de usá-las.
4. Em `MAPINFO`, registre o jogador com `GameInfo { PlayerClasses = "FnafPlayer" }`. Troque `DoomPlayer` no exemplo pela classe base apropriada ao mod.
5. Vincule `+user1` a uma tecla para correr. O botão é configurável por `SprintButton`. Use os controles normais de agachar e pular.

O exemplo usa o movimento nativo como base. Sprint consome stamina enquanto há entrada para frente. Agachar com velocidade suficiente inicia o slide. Segurar pulo habilita saltos repetidos quando o bhop está ativo. Para vault, avance e pressione pulo diante de um obstáculo baixo com espaço livre acima. O vault aplica velocidade ao jogador e mantém a colisão normal do motor.

## Configuração

Os valores de cada addon podem ser sobrescritos dentro de seu bloco. Distâncias e velocidades usam unidades do mapa e unidades por tic, respectivamente. Durações e atrasos usam segundos. Consumo e regeneração usam pontos por segundo.

| Addon | Campos |
| --- | --- |
| `RNSourceMovement` | `WalkScale`, `SprintScale`, `CrouchScale`, `SprintButton`, `EnableSprint`, `EnableStamina`, `StaminaMax`, `SprintDrain`, `StaminaRegen`, `RegenDelay`, `StaminaResume` |
| Slide | `EnableSlide`, `SlideMinSpeed`, `SlideImpulse`, `SlideDuration`, `SlideDrag` |
| Bhop | `EnableBhop`, `AirAcceleration`, `AirWishSpeed` |
| `RNContextParkour` | `EnableVault`, `Reach`, `ProbeHeight`, `ClearanceHeight`, `LandingDistance`, `VaultLift`, `VaultSpeed`, `Cooldown` |
| Movimento | `GroundSpeed`, `GroundAcceleration`, `GroundFriction`, `MoveInputScale` |
| Salto e movimento vertical | `JumpSpeed`, `SwimJumpSpeed`, `FlyJumpSpeed`, `VerticalSpeedScale` |
| Anel de stamina | `ShowStaminaBar`, `StaminaRingRadius`, `StaminaRingThickness`, `StaminaRingStartAngle`, `StaminaBarFill`, `StaminaBarLow`, `StaminaBarBack` |
| Câmera | `CameraEnabled`, `CameraResponse`, `CameraCrouchResponse`, `CameraFrequency`, `CameraWalkBob`, `CameraRunBob`, `CameraStrafeRoll`, `CameraSlideRoll`, `CameraSlideDrop`, `CameraVaultLift`, `CameraVaultPitch`, `CameraVaultDuration` |

Os valores padrão ficam em `InitDefaults()` de cada addon. `StaminaResume` determina o limiar de recuperação após esgotamento. `SlideDrag` é um multiplicador por tic entre zero e um. O vault usa sondagens de linha e pode exigir ajustes para a geometria do mapa. Ele não realiza escalada contínua nem teletransporte.

O controlador tem prioridade de movimento 2 e o parkour tem prioridade 1. O motor executa apenas o driver de maior prioridade. Sem addons de movimento, o fluxo original continua ativo. O controlador usa aceleração própria e preserva a resolução de colisões do motor. A câmera do controlador aplica interpolação por tic para agachar, correr, strafe, slide e vault. Desative `CameraEnabled` se outro sistema controlar a câmera.

Com um driver ativo, o motor encaminha agachamento e movimento ao addon escolhido e deixa de chamar `CheckCrouch`, `MovePlayer`, `CheckJump` e `CheckMoveUpDown` pelo fluxo padrão. O controlador implementa entrada, aceleração, salto e movimento vertical. O solucionador de colisões do motor continua ativo. Quando o parkour é o único driver, ele usa um controlador interno com sprint, slide e bhop desativados. Os campos `FallbackGroundSpeed`, `FallbackAcceleration` e `FallbackFriction` ajustam esse controlador.

O controlador usa exclusivamente seus parâmetros de velocidade e a entrada dos controles. Ele ignora `PlayerPawn.Speed`, `ForwardMove`, `SideMove` e `JumpZ`. Sem driver ativo, esses valores voltam a reger a movimentação padrão.

O anel de stamina aparece ao redor da retícula enquanto o controlador e a stamina estiverem ativos. O raio e a espessura usam uma resolução de referência de 720 pixels de altura. O ângulo inicial usa graus, com -90 no topo. Os antigos campos `StaminaBarWidth`, `StaminaBarHeight` e `StaminaBarOffset` permanecem disponíveis para compatibilidade, mas não afetam o anel. As cores podem ser definidas em ZScript com `Color(r, g, b)`. HUDs personalizados que sobrescrevem `Draw` precisam chamar `Super.Draw` para exibir o anel.

`MovementEnabled` liga ou desliga cada driver. Com ambos desligados, o player volta ao controle padrão. Na troca de driver, a velocidade horizontal anterior é zerada uma vez para evitar carregar o impulso do controlador anterior. A velocidade vertical é preservada.

Para criar um driver próprio, implemente `MovementPriority()`, `DriveCrouch()` e `DriveMovement()`. Uma prioridade positiva habilita o driver. Em caso de empate, vence o primeiro registrado. Os métodos de movimento da classe base RNPlug não executam o movimento padrão.

Quando o parkour roda sozinho, ele pode animar o vault com `VaultCameraEnabled`, `VaultCameraDuration`, `VaultCameraLift`, `VaultCameraPitch` e `VaultCameraResponse`. Com o controlador presente, a câmera dele trata o vault.

O arquivo `language.csv` do PK3 base é gerado pelo alvo de tradução ENGINE do CMake. Ao empacotar manualmente, gere-o antes com `python libraries/Translation/scripts/compile.py --recipe ENGINE --output wadsrc/static/language.csv`. O empacotador rejeita a ausência desse arquivo no diretório de recursos do motor.

## Integração direta com ZScript

Também é possível dispensar a compilação de RNScript e configurar os addons em ZScript.

```c
class FnafPlayer : DoomPlayer
{
    override void RNConfigurePlugins()
    {
        Super.RNConfigurePlugins();
        let movement = RNSourceMovement(new("RNSourceMovement"));
        movement.InitDefaults();
        movement.SprintScale = 1.4;
        movement.EnableBhop = false;
        RNAddPlugin(movement);
    }
}
```

O compilador RNScript traduz `Plugins { Tipo { Campo = valor; } }` para esse método. Para usar o bloco dentro de uma classe ZScript com outros métodos, escreva o arquivo normalmente e execute `python tools/rnscript.py --zscript Entrada.zs Saida.zs`. Inclua a saída no pacote. A classe deve usar um cabeçalho simples `class Nome : Base` e não declarar também `RNConfigurePlugins`. O motor carrega a saída ZScript, portanto a expansão acontece antes de empacotar o mod.

A linguagem aceita classes com uma classe base, blocos de addons e valores literais numéricos, booleanos, strings ou identificadores ZScript. O compilador ZScript verifica tipos e nomes dos campos. Para lógica arbitrária, escreva uma classe ZScript.

## Criar addons

Herda de `RNPlug` e implemente os métodos necessários. Declare campos públicos configuráveis e inicialize seus valores em `InitDefaults()`. O compilador chama esse método antes de aplicar os campos do bloco. `Start()` roda após a configuração, quando o addon é registrado.

```c
class RNExample : RNPlug
{
    double Lift;
    override void InitDefaults() { Lift = 2.; }
    override void AfterMove(PlayerPawn pawn) {}
}
```

Cada jogador recebe instâncias próprias. `Prepare` roda antes de agachar, `BeforeMove` antes do movimento e salto nativos e `AfterMove` depois, em ordem inversa. O registro segue a ordem dos blocos. Restaure alterações temporárias em `AfterMove`. `RNGetPlugin` permite consultar uma instância pelo tipo exato, por exemplo para exibir a stamina no HUD.

## Testes

Execute `python -m unittest discover -s tools/tests -p test_rnscript.py` para testar o compilador. Para validar o comportamento no jogo, carregue o mod, teste os controles em terreno plano, sob tetos baixos, em degraus e diante de obstáculos altos. Valide também as regras de salto e agachamento do mapa. A predição em multiplayer e a compatibilidade com saves de versões anteriores precisam de testes específicos.
