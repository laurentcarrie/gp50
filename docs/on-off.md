---
title: "GP-50 : comprendre ON/OFF, FS et la couleur des boutons"
lang: fr
---

# En bref

Un patch mémorise **trois choses différentes** :

| Réglage | Où | Ce qu'il dit |
|---|---|---|
| **ON/OFF** | un par module | le module traite le son, ou non, au chargement du patch |
| **FootSw (FS)** | un par module | quel bouton commande le module : aucun, A (FS 1) ou B (FS 2) |
| **Couleur du voyant** | un par bouton (A, B) | vert ou rouge au chargement du patch |

Le point qui prête à confusion : **la couleur du bouton est enregistrée à part**. La pédale ne la
déduit pas de l'état des modules quand elle charge un patch.

# Les deux modes des boutons (manuel)

| Mode | Voyants | Effet d'un appui |
|---|---|---|
| **Patch** | bleus | change de patch |
| **Pedal** (souvent appelé *Stomp*) | verts ou rouges | allume ou éteint les modules affectés au bouton |

On change de mode par un appui long sur B, ou dans les réglages globaux.

Limites : un module ne va que sur un bouton, et un bouton commande 3 modules au plus.

Les deux boutons ensemble : un appui ouvre l'accordeur, un appui long (plus de 2 secondes) ouvre le looper.

# Ce que fait un appui (mode Pedal)

Un appui **inverse** l'état du bouton : les modules affectés passent de ON à OFF (ou l'inverse), et le
voyant change de couleur. Il ne « met » pas à ON : il bascule à partir de l'état chargé.

Exemple avec un seul module sur A, enregistré **ON** avec un voyant **vert** :

| Moment | Module | Voyant A |
|---|---|---|
| chargement | ON | vert |
| 1er appui | OFF | rouge |
| 2e appui | ON | vert |

Ici, vert correspond au module actif : le code est inversé par rapport à l'habitude.

Le même module enregistré **ON** avec un voyant **rouge** :

| Moment | Module | Voyant A |
|---|---|---|
| chargement | ON | rouge |
| 1er appui | OFF | vert |
| 2e appui | ON | rouge |

Ici, **rouge = actif** : c'est le cas cohérent.

# Changer de patch, éteindre la pédale

Constaté sur votre pédale : après un transfert depuis le laptop, le voyant peut garder son ancienne couleur,
même en changeant de patch et en revenant. Après avoir éteint et rallumé la pédale, il montre bien la
couleur enregistrée.

Au chargement, on retrouve ce qui a été **enregistré** (bouton SAVE). Les appuis non enregistrés sont
perdus.

# Plusieurs modules sur le même bouton

Chacun bascule à partir de son propre état. Avec un module ON et un autre OFF sur A, un appui les échange :
on passe d'un son à l'autre. Une seule couleur ne peut alors pas décrire les deux.

# Dans l'application

| Élément | Ce qu'il montre |
|---|---|
| colonne **État** | ON/OFF du module dans le patch |
| colonne **FS** | bouton affecté |
| colonnes **A** / **B** | l'état du module sur ce bouton (rouge si ON, vert si OFF), et **non** la couleur du voyant |
| grands boutons **Bout.** | la couleur du voyant enregistrée dans le patch |

L'application ne change jamais la couleur d'elle-même : toutes les combinaisons sont permises.

# Sources et limites

**Manuel GP-50** (firmware 1.0.5, pages imprimées 10, 11 et 15),
[copie consultée sur ManualsLib](https://www.manualslib.com/manual/4176158/Valeton-Gp-50.html) : les modes,
l'affectation, les limites, les combinaisons A + B. Il indique que le voyant passe du vert au rouge selon
l'état, **sans dire** quelle couleur veut dire ON, ni si la couleur est enregistrée.

**Observations sur votre pédale** (non documentées par Valeton) :

- la couleur de chaque bouton est enregistrée dans le patch (octets 509 et 510 : 05 vert, 06 rouge) ;
- après transfert, on retrouve la couleur du fichier, quel que soit l'état des modules ;
- en appuyant sur A, les modules qui lui étaient affectés ont basculé.

Essai sur le patch 96, avec sur A un module OFF (DST) et deux ON (AMP, MOD), voyant rouge : après un appui sur A,
DST est passé à ON, AMP et MOD à OFF, et le voyant au vert. Chaque module bascule bien séparément.
