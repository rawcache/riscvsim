addi sp, sp, -16
li t0, 0x10000004d
sd t0, 0(sp)
sd t0, 8(sp)
ld t1, 8(sp)
addi sp, sp, 16
