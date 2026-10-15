# 0007 — Strength estimates: cuts in equilibrium, beam theory, safety factors

- Status: accepted, implemented (spec §16.9, 2026-10-16).
- Date: 2026-10-16
- Amends ADR 0006 item 6 ("strength is unverified in v1 unless a rule can
  decide it") and the research note's P4, §7 ("mechanical properties are
  scores, not MPa") and §9 (FEA is a non-goal, which stands).

## Context

A `load` was always `unverified`: its only effects were ranking materials,
choosing perimeters and infill, and noting how it runs to the layers. So
nothing could say that a 4mm PLA shelf on a sharp corner breaks under 4 kg,
and remedies couldn't offer the gusset or fillet a maker would add (the
research note's catalogue had them, waiting for a rule to fail).

The user asked for strength and force estimation, validation, and gusset
remedies. A real answer needs three things the language didn't have: where
the part is held, material strengths in MPa, and a method that is honest
about its precision and runs fast enough to verify a dozen remedy
candidates per finding.

## Decision

1. **`load … held: faces`** says where the body is held. It needs `on:`.
   Without it a load stays unverified, so existing files don't change
   status. Supports aren't a separate requirement: each load names its own
   (a `def` or binding can share them).
2. **Cuts in equilibrium, beam theory across them.** The body as made is
   cut by planes (axes and diagonals, evenly spaced and through each inner
   corner) that leave all `held:` faces on one side. The load is spread
   evenly over its faces, so the free side's share and its centroid are
   exact, and so are the force and moment each cut carries, whatever the
   shape. Only their distribution across the cut is approximate: linear
   normal stress, peak shear 1.5 × mean, Saint-Venant torsion, von Mises.
   The weakest point decides.
3. **Corrections that make remedies meaningful:** a stress concentration
   factor at inner corners (`1 + 0.25 √(t / r)`, capped at 3, scaled by
   how sharply the corner turns and how far its edge lies across the
   stress); FDM layer strength by the cut's angle to the layers; FDM
   infill inside a solid shell of perimeters.
4. **Safety factors by duty** stand in for what the method leaves out:
   2 static, 4 cyclic (fatigue), 5 impact (unknown energy).
5. **Materials get `strength` and `layer_strength` in MPa**, generic
   figures on the low side, overridable by profiles. They are shown in
   notes with "about" and the factor, next to "a beam estimate …, not a
   test".
6. **A new status, `estimated`,** for a load whose estimate holds, kept
   apart from `met` (P4: an estimate isn't a check). A shortfall is
   `violated` and a finding of the new rule `strength`, which remedies
   fix with fillets, gussets (on the corner's edge, verified, smallest
   first), a thicker section, or a turn for FDM. They are verified like
   all remedies: the rule must pass afterwards.
7. **Connected pieces and joints** (amended 2026-10-16). A cut counts only
   material that connects the loaded part to an anchored one (a piece on
   the held side with a `held:` face). Before, every section a plane met
   counted as one beam, so a part fixed at one end only, such as a
   carabiner's gate, made the frame look as strong as a closed loop.
   `bear A on: B` (a body statement) says where a gap closes under load;
   the estimate joins the pieces there, as if bonded, and skips cuts
   between a joint's faces. The user asked for a carabiner whose gate
   carries load, which needs exactly this. Alternatives: a label on
   `load` (but joints serve every load of the body, and one label can't
   say which faces pair up); contact mechanics that checks a joint pushes
   (out of scope for a beam estimate, like bolt stresses).

## Alternatives

- **FEA (voxel or tetrahedral):** more accurate on blobby parts, but slow
  on an 8 GB laptop, many seconds per evaluation and so too slow for
  remedy verification, and its colour plots read as a guarantee the
  inputs (printed material, layer bonding, infill) can't support.
- **Only the root section between `on:` and `held:`:** simpler, but it
  misses the corner where most printed brackets break, and the line between
  the faces isn't the load path in an L.
- **Scores instead of MPa:** they can't give a factor, so they can't fail
  a rule.

## Consequences

- Loads with `held:` can be violated now: a warning, never an error.
- Every body with a `load` gets a `strength` check (not checked without
  `held:`), so `check` output of such bodies has one more line.
- The figures are tuned, not calibrated: the corner factor is a rough
  fit to Peterson's charts, and the material strengths are generic. A
  profile's `override` is the place for measured ones.
- Not covered: buckling, deflection (`flex` stays unverified), creep,
  contact and bolt stresses (a `bear` joint is taken as bonded), loads shared by several bodies, wall
  thickness inside the infill pattern.
