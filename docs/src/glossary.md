# Glossary

| Object | Definition |
|---|---|
| Droplet | One unit of liquid with a concentration. A target asks for a droplet, so repeated targets count as repeated outputs. |
| Tick | An integer representing a concentration in units of 1/256. |
| Mix | A physical operation consuming two equal-volume droplets and yielding two droplets at their mean concentration. |
| Recipe | A way to build a droplet from available inputs. An individual logical recipe may appear inside several outputs. |
| Mixer graph | The dependency graph of the selected mix and dispense operations. Sharing an intermediate means counting the physical outputs needed at that vertex. |
| Extraction | The process of choosing a finite acyclic plan from the candidates. |
| Regularization | The step that turns a candidate into a physically usable graph and chooses how to duplicate or store droplets. |
| Pinned design | An existing group of mixer choices held fixed while testing another target's contribution. |
