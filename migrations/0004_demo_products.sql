-- Demo shops sell what a real app sells. The ones already made keep their products, under the new names.
UPDATE products SET name = '1,000 credits', description = 'Used as you work.' WHERE app_id LIKE 'demo:%' AND name = 'Rubber duck';
UPDATE products SET name = 'Pro plan', description = 'Everything in the app, renewed every month.' WHERE app_id LIKE 'demo:%' AND name = 'Coffee club';
UPDATE products SET name = 'Company licence', description = 'One payment, for everyone you work with.' WHERE app_id LIKE 'demo:%' AND name = 'Moon rock';
