# From droplets to plans

Whisk plans dilutions for devices that mix two equal-volume droplets and split
the mixture into two outputs. Give it the concentrations you can dispense and
the concentrations you want. It returns a mix plan and prices the physical
operations. The repository retains the original executable name `fluido`.

For example, stock at 1.0 and buffer at 0.0 produce two droplets at 0.5.
Mix one of those droplets with another buffer droplet to get 0.25. Reuse a
spare droplet when another target needs the same intermediate. Whisk can
search several targets together and account for that reuse.

## From a number to an operation

A **tick** is the integer coordinate of a concentration. A tick represents
a fraction of stock, and a **droplet** carries one tick value. A **mix**
consumes two droplets and produces two more at the same new concentration.
A **plan** specifies such operations and the outputs that flow into each
of them. The target tick constrains the plan's shape. The requested number
of droplets constrains its physical instances.

The search uses a concentration grid with spacing 1/256. Inputs and targets are
rounded to the nearest grid point. The search admits a 1:1 mix at a grid
concentration when the two input ticks sum to twice the output tick.
Whisk works with the ideal equal-volume model. The repository also contains
separate experiments that evaluate the effect of physical split error.

[Run your first dilution](usage.md).
