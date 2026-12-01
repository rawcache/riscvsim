.data
value: .word 41
.text
addi x4, x0, 1
la x2, value
lw x1, 0(x2)
add x3, x1, x4
