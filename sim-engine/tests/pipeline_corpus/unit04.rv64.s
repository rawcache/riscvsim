addi x1, x0, 3
addi x2, x0, 0
loop: addi x2, x2, 1
addi x1, x1, -1
bne x1, x0, loop
addi x3, x0, 99
